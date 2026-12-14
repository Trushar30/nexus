//! `Node`: the daemon. Owns the QUIC endpoint, discovery, the paired-device store, the
//! pairing state machines and the sync engines, and publishes everything as `NexusEvent`s.
//!
//! Everything is event-driven: an accept loop, one reader + one writer task per connection,
//! and a discovery task. No timers poll for state.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use quinn::{Connection, Endpoint};
use tokio::sync::{broadcast, mpsc, oneshot};
use tracing::{debug, info, warn};

use crate::clipboard::{ClipContent, ClipboardEngine, ClipboardProvider};
use crate::files::{self, FileTransfers, TransferInfo};
use crate::discovery::{DiscoveredEvent, Discovery};
use crate::error::{Error, Result};
use crate::events::{DiscoveredPeer, NexusEvent, EVENT_CAPACITY};
use crate::pairing::{self, ArmedCode, Exchange, PairingKeys, Role};
use crate::proto::{
    envelope::Payload, Capability, ClipboardUpdate, DeviceInfo, DeviceKind, DeviceStatus, Envelope, Hello,
    Notification, NotificationAction, PairConfirm, PairRequest, Ping, Pong,
};
use crate::store::{Identity, PairedDevice, Store};
use crate::transport;
use crate::{now_ms, now_us, PROTOCOL_VERSION};

const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);
const PAIR_TIMEOUT: Duration = Duration::from_secs(30);
const PING_TIMEOUT: Duration = Duration::from_secs(10);

/// Configuration for [`Node::start`].
#[derive(Clone)]
pub struct NodeConfig {
    pub name: String,
    pub kind: DeviceKind,
    /// Holds `nexus.db` (identity + paired devices).
    pub data_dir: PathBuf,
    /// QUIC listen address. Port 0 picks a free port (announced over mDNS).
    pub listen: SocketAddr,
    /// Announce and browse on mDNS.
    pub discovery: bool,
    /// Where accepted remote clipboard text is written.
    pub clipboard: Option<Arc<dyn ClipboardProvider>>,
    pub capabilities: Vec<Capability>,
    /// Where received files are saved (`~/Downloads/Nexus` by default). Partial files live
    /// in its `.partial/` subfolder until verified.
    pub download_dir: PathBuf,
    /// Test hook: sleep between file chunks so a transfer can be interrupted mid-way.
    #[doc(hidden)]
    pub file_chunk_delay: Option<Duration>,
}

impl NodeConfig {
    pub fn new(name: impl Into<String>, kind: DeviceKind, data_dir: impl Into<PathBuf>) -> Self {
        let data_dir: PathBuf = data_dir.into();
        let data_dir_fallback = || data_dir.join("downloads");
        Self {
            name: name.into(),
            kind,
            data_dir: data_dir.clone(),
            listen: SocketAddr::from(([0, 0, 0, 0], 0)),
            discovery: true,
            clipboard: None,
            capabilities: vec![Capability::Clipboard, Capability::Notifications, Capability::Files],
            download_dir: files::default_download_dir().unwrap_or_else(data_dir_fallback),
            file_chunk_delay: None,
        }
    }
}

/// A live connection to one peer.
#[derive(Clone)]
pub(crate) struct PeerLink {
    pub(crate) conn: Connection,
    tx: mpsc::UnboundedSender<Envelope>,
    info: DeviceInfo,
    fp: [u8; 32],
    paired: Arc<AtomicBool>,
    dialed_by_me: bool,
}

impl PeerLink {
    fn alive(&self) -> bool {
        self.conn.close_reason().is_none()
    }
    fn is_paired(&self) -> bool {
        self.paired.load(Ordering::Acquire)
    }
}

enum InitState {
    AwaitResponse(Exchange),
    AwaitAck { keys: PairingKeys },
}

struct PendingInit {
    state: Option<InitState>,
    done: oneshot::Sender<Result<PairedDevice>>,
}

struct PendingResp {
    keys: PairingKeys,
    mac_i_expected_fp: ([u8; 32], [u8; 32]),
}

/// This device's DND state, synced last-writer-wins.
#[derive(Debug, Clone, Copy, Default)]
struct Dnd {
    on: bool,
    /// Mirror DND to/from peers that also sync.
    sync: bool,
    changed_at_ms: u64,
}

pub(crate) struct Inner {
    me: DeviceInfo,
    fp: [u8; 32],
    identity: Identity,
    endpoint: Endpoint,
    store: Store,
    events: broadcast::Sender<NexusEvent>,
    peers: Mutex<HashMap<String, PeerLink>>,
    discovered: Mutex<HashMap<String, DiscoveredPeer>>,
    armed: Mutex<Option<ArmedCode>>,
    pending_init: Mutex<HashMap<String, PendingInit>>,
    pending_resp: Mutex<HashMap<String, PendingResp>>,
    pings: Mutex<HashMap<u64, oneshot::Sender<Duration>>>,
    clipboard: ClipboardEngine,
    provider: Option<Arc<dyn ClipboardProvider>>,
    next_id: AtomicU64,
    discovery: Mutex<Option<Discovery>>,
    pub(crate) files: FileTransfers,
    dnd: Mutex<Dnd>,
    peer_status: Mutex<HashMap<String, DeviceStatus>>,
}

pub(crate) fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

/// Handle to a running Nexus node. Cheap to clone.
#[derive(Clone)]
pub struct Node {
    inner: Arc<Inner>,
}

impl Node {
    /// Load or create the identity, bind QUIC, start mDNS and the accept loop.
    pub async fn start(config: NodeConfig) -> Result<Node> {
        std::fs::create_dir_all(&config.data_dir)?;
        let store = Store::open(config.data_dir.join("nexus.db"))?;
        let identity = match store.identity()? {
            Some(id) => id,
            None => {
                let id = transport::generate_identity()?;
                store.save_identity(&id)?;
                id
            }
        };
        let fp = transport::fingerprint(&identity.cert_der);
        let id = transport::device_id(&fp);
        let me = DeviceInfo {
            id: id.clone(),
            name: config.name.clone(),
            kind: config.kind as i32,
            capabilities: config.capabilities.iter().map(|c| *c as i32).collect(),
            os_version: std::env::consts::OS.to_string(),
            app_version: env!("CARGO_PKG_VERSION").to_string(),
        };
        let endpoint = transport::bind(&identity, config.listen)?;
        let local = endpoint.local_addr()?;
        let (events, _) = broadcast::channel(EVENT_CAPACITY);

        let inner = Arc::new(Inner {
            me,
            fp,
            identity,
            endpoint,
            store,
            events,
            peers: Mutex::default(),
            discovered: Mutex::default(),
            armed: Mutex::default(),
            pending_init: Mutex::default(),
            pending_resp: Mutex::default(),
            pings: Mutex::default(),
            clipboard: ClipboardEngine::new(id.clone()),
            provider: config.clipboard.clone(),
            next_id: AtomicU64::new(1),
            discovery: Mutex::default(),
            files: FileTransfers::new(config.download_dir.clone(), config.file_chunk_delay),
            dnd: Mutex::new(Dnd { on: false, sync: true, changed_at_ms: 0 }),
            peer_status: Mutex::default(),
        });

        tokio::spawn(accept_loop(inner.clone()));

        if config.discovery {
            let (disc, rx) = Discovery::start(&inner.me, local.port())?;
            *lock(&inner.discovery) = Some(disc);
            tokio::spawn(discovery_loop(inner.clone(), rx));
        }

        // Reconnect to paired peers at their last known address (works without mDNS too).
        for p in inner.store.peers()? {
            if let Some(addr) = p.last_addr.as_deref().and_then(|a| a.parse::<SocketAddr>().ok()) {
                let inner = inner.clone();
                tokio::spawn(async move {
                    if let Err(e) = dial_and_establish(&inner, addr, Some(p.fingerprint)).await {
                        debug!(peer = %p.id, "reconnect to last address failed: {e}");
                    }
                });
            }
        }

        info!(id = %id, %local, "nexus node started");
        inner.emit(NexusEvent::Started { id, addr: local });
        Ok(Node { inner })
    }

    pub fn id(&self) -> &str {
        &self.inner.me.id
    }

    pub fn info(&self) -> &DeviceInfo {
        &self.inner.me
    }

    /// Hex SHA-256 of this node's certificate (show it in "About this device").
    pub fn fingerprint(&self) -> String {
        hex::encode(self.inner.fp)
    }

    pub fn local_addr(&self) -> Result<SocketAddr> {
        Ok(self.inner.endpoint.local_addr()?)
    }

    /// Subscribe to the event bus.
    pub fn events(&self) -> broadcast::Receiver<NexusEvent> {
        self.inner.events.subscribe()
    }

    pub fn paired_devices(&self) -> Result<Vec<PairedDevice>> {
        self.inner.store.peers()
    }

    pub fn discovered(&self) -> Vec<DiscoveredPeer> {
        lock(&self.inner.discovered).values().cloned().collect()
    }

    /// Ids of peers with a live connection, with whether each is paired.
    pub fn connected(&self) -> Vec<(DeviceInfo, bool)> {
        lock(&self.inner.peers)
            .values()
            .filter(|l| l.alive())
            .map(|l| (l.info.clone(), l.is_paired()))
            .collect()
    }

    /// Generate and arm a fresh 6-digit code that a peer can use to pair with us.
    pub fn arm_pairing(&self) -> String {
        let armed = ArmedCode::new();
        let code = armed.code.clone();
        *lock(&self.inner.armed) = Some(armed);
        self.inner.emit(NexusEvent::PairingCodeArmed { code: code.clone() });
        code
    }

    /// Dial an address directly (no mDNS needed, e.g. over Tailscale). Returns the peer id.
    pub async fn connect(&self, addr: SocketAddr) -> Result<String> {
        dial_and_establish(&self.inner, addr, None).await
    }

    /// Pair with `peer` (a discovered or connected device id) using the code it displays.
    pub async fn pair_with(&self, peer: &str, code: &str) -> Result<PairedDevice> {
        if !pairing::is_valid_code(code) {
            return Err(Error::Pairing("code must be 6 digits".into()));
        }
        let inner = &self.inner;
        let link = ensure_link(inner, peer).await?;
        if link.is_paired() {
            if let Some(p) = inner.store.peer(peer)? {
                return Ok(p);
            }
        }
        let (ex, msg) = Exchange::start(Role::Initiator, code, &inner.me.id, peer);
        let (tx, rx) = oneshot::channel();
        lock(&inner.pending_init)
            .insert(peer.to_string(), PendingInit { state: Some(InitState::AwaitResponse(ex)), done: tx });
        inner.send_raw(
            peer,
            Payload::PairRequest(PairRequest { device: Some(inner.me.clone()), spake_msg: msg }),
        )?;
        match tokio::time::timeout(PAIR_TIMEOUT, rx).await {
            Ok(Ok(res)) => res,
            Ok(Err(_)) => Err(Error::Closed),
            Err(_) => {
                lock(&inner.pending_init).remove(peer);
                Err(Error::Timeout)
            }
        }
    }

    /// Forget a paired device (its connection is closed).
    pub fn unpair(&self, peer: &str) -> Result<bool> {
        if let Some(link) = lock(&self.inner.peers).remove(peer) {
            link.conn.close(0u32.into(), b"unpaired");
        }
        self.inner.store.remove_peer(peer)
    }

    /// Send an envelope to a paired peer. `from`, `id` and `ts_ms` are filled in if empty.
    pub async fn send(&self, peer: &str, mut env: Envelope) -> Result<()> {
        let link = ensure_link(&self.inner, peer).await?;
        if !link.is_paired() {
            return Err(Error::NotPaired(peer.to_string()));
        }
        if matches!(env.payload, Some(Payload::Notification(_))) && link.info.kind == DeviceKind::Tv as i32 {
            return Err(Error::Protocol("notifications are never routed to a TV".into()));
        }
        self.inner.stamp(&mut env);
        link.tx.send(env).map_err(|_| Error::NotConnected(peer.to_string()))
    }

    /// Round-trip time to a connected peer. Retries on the current link if the one the ping
    /// went out on was replaced (simultaneous-dial dedupe) before the pong came back.
    pub async fn ping(&self, peer: &str) -> Result<Duration> {
        let nonce: u64 = rand::random();
        let (tx, mut rx) = oneshot::channel();
        lock(&self.inner.pings).insert(nonce, tx);
        let attempt = PING_TIMEOUT / 3;
        let mut result = Err(Error::Timeout);
        for _ in 0..3 {
            if let Err(e) = self.inner.send_raw(peer, Payload::Ping(Ping { nonce, sent_at_us: now_us() })) {
                if !await_link(&self.inner, peer, attempt).await {
                    result = Err(e);
                    break;
                }
                continue;
            }
            match tokio::time::timeout(attempt, &mut rx).await {
                Ok(Ok(rtt)) => return Ok(rtt),
                Ok(Err(_)) => {
                    result = Err(Error::Closed);
                    break;
                }
                Err(_) => continue,
            }
        }
        lock(&self.inner.pings).remove(&nonce);
        result
    }

    /// Report that the local clipboard text changed (called by the platform clipboard
    /// watcher). Broadcasts to every connected paired peer unless the change is an echo.
    /// Returns the number of peers it was sent to.
    pub fn clipboard_changed(&self, text: &str) -> usize {
        self.clipboard_changed_content(&ClipContent::Text(text.to_owned()))
    }

    /// Like [`Self::clipboard_changed`] for any clipboard content (text or PNG image).
    /// Content over the size limits (`clipboard::MAX_IMAGE_BYTES` / `MAX_TEXT_BYTES`) is
    /// not sent.
    pub fn clipboard_changed_content(&self, content: &ClipContent) -> usize {
        let Some(update) = self.inner.clipboard.local_changed_content(content) else {
            return 0;
        };
        self.inner.broadcast(|_| true, Payload::Clipboard(update))
    }

    /// Mirror a notification to every connected paired device except TVs (a TV never gets
    /// notifications). Returns the number of devices it went to.
    pub fn notify(&self, mut n: Notification) -> usize {
        if n.id.is_empty() {
            n.id = files::new_transfer_id();
        }
        if n.posted_at_ms == 0 {
            n.posted_at_ms = now_ms();
        }
        self.inner.broadcast(|l| l.info.kind != DeviceKind::Tv as i32, Payload::Notification(n))
    }

    /// Answer a notification that `peer` mirrored to us (inline reply goes back to its origin).
    pub async fn reply_to_notification(&self, peer: &str, notification_id: &str, text: &str) -> Result<()> {
        let action = NotificationAction {
            notification_id: notification_id.into(),
            action_id: "reply".into(),
            reply_text: text.into(),
        };
        self.send(peer, Envelope { payload: Some(Payload::NotificationAction(action)), ..Default::default() }).await
    }

    /// This device's Do Not Disturb state.
    pub fn dnd(&self) -> bool {
        lock(&self.inner.dnd).on
    }

    /// Turn DND on/off here and tell every paired peer. Peers that sync DND mirror it.
    pub fn set_dnd(&self, on: bool) {
        let changed = {
            let mut d = lock(&self.inner.dnd);
            let changed = d.on != on;
            d.on = on;
            d.changed_at_ms = now_ms().max(d.changed_at_ms + 1);
            changed
        };
        let status = self.inner.status();
        self.inner.broadcast(|_| true, Payload::Status(status));
        if changed {
            self.inner.emit(NexusEvent::DndChanged { on, from: None });
        }
    }

    /// Whether this device mirrors DND to and from peers (default on).
    pub fn set_dnd_sync(&self, sync: bool) {
        lock(&self.inner.dnd).sync = sync;
        let status = self.inner.status();
        self.inner.broadcast(|_| true, Payload::Status(status));
    }

    pub fn dnd_sync(&self) -> bool {
        lock(&self.inner.dnd).sync
    }

    /// Last status a peer reported (DND, ...).
    pub fn peer_status(&self, peer: &str) -> Option<DeviceStatus> {
        lock(&self.inner.peer_status).get(peer).copied()
    }

    /// Offer a file to a paired peer. Returns at once with the transfer's info; progress,
    /// completion and failure arrive as `File*` events. If the peer is offline the offer
    /// goes out when it reconnects.
    pub async fn send_file(&self, peer: &str, path: impl AsRef<std::path::Path>) -> Result<TransferInfo> {
        let link = ensure_link(&self.inner, peer).await?;
        if !link.is_paired() {
            return Err(Error::NotPaired(peer.to_string()));
        }
        files::send_file(&self.inner, peer, path.as_ref()).await
    }

    /// Accept an offered file (`NexusEvent::FileOffered`). Resumes from a partial file if
    /// one exists.
    pub fn accept_file(&self, transfer_id: &str) -> Result<()> {
        files::start_receiving(&self.inner, transfer_id)
    }

    pub fn decline_file(&self, transfer_id: &str) -> Result<()> {
        files::decline(&self.inner, transfer_id)
    }

    /// Cancel a transfer in either direction (partial data is deleted).
    pub fn cancel_transfer(&self, transfer_id: &str) -> Result<()> {
        files::cancel(&self.inner, transfer_id)
    }

    /// Where received files are saved.
    pub fn download_dir(&self) -> &std::path::Path {
        &self.inner.files.download_dir
    }

    /// Close the connection to `peer` without unpairing (it reconnects on discovery, on
    /// `connect`, or when the peer dials us).
    pub fn disconnect(&self, peer: &str) -> bool {
        match lock(&self.inner.peers).get(peer) {
            Some(link) => {
                link.conn.close(0u32.into(), b"disconnect");
                true
            }
            None => false,
        }
    }

    /// Close all connections and stop announcing.
    pub fn shutdown(&self) {
        lock(&self.inner.discovery).take();
        self.inner.endpoint.close(0u32.into(), b"shutdown");
    }
}

impl Inner {
    pub(crate) fn emit(&self, ev: NexusEvent) {
        let _ = self.events.send(ev);
    }

    fn envelope(&self, payload: Payload) -> Envelope {
        let mut env = Envelope { payload: Some(payload), ..Default::default() };
        self.stamp(&mut env);
        env
    }

    fn stamp(&self, env: &mut Envelope) {
        if env.id == 0 {
            env.id = self.next_id.fetch_add(1, Ordering::Relaxed);
        }
        if env.from.is_empty() {
            env.from = self.me.id.clone();
        }
        if env.ts_ms == 0 {
            env.ts_ms = now_ms();
        }
    }

    pub(crate) fn link(&self, peer: &str) -> Option<PeerLink> {
        lock(&self.peers).get(peer).filter(|l| l.alive()).cloned()
    }

    /// Queue `payload` to every live paired link matching `filter`. Returns how many.
    fn broadcast(&self, filter: impl Fn(&PeerLink) -> bool, payload: Payload) -> usize {
        let links: Vec<PeerLink> =
            lock(&self.peers).values().filter(|l| l.alive() && l.is_paired() && filter(l)).cloned().collect();
        links.iter().filter(|l| l.tx.send(self.envelope(payload.clone())).is_ok()).count()
    }

    fn status(&self) -> DeviceStatus {
        let d = *lock(&self.dnd);
        DeviceStatus { dnd: d.on, dnd_sync: d.sync, dnd_changed_at_ms: d.changed_at_ms }
    }

    /// Queue a payload on a peer's control stream regardless of pairing state.
    pub(crate) fn send_raw(&self, peer: &str, payload: Payload) -> Result<()> {
        let link = self.link(peer).ok_or_else(|| Error::NotConnected(peer.to_string()))?;
        link.tx.send(self.envelope(payload)).map_err(|_| Error::NotConnected(peer.to_string()))
    }
}

/// Return a live link to `peer`, dialing its discovered or last known address if needed.
async fn ensure_link(inner: &Arc<Inner>, peer: &str) -> Result<PeerLink> {
    if let Some(l) = inner.link(peer) {
        return Ok(l);
    }
    let paired = inner.store.peer(peer)?;
    let mut addrs: Vec<SocketAddr> =
        lock(&inner.discovered).get(peer).map(|d| d.addrs.clone()).unwrap_or_default();
    if let Some(a) = paired.as_ref().and_then(|p| p.last_addr.as_deref()).and_then(|a| a.parse().ok()) {
        addrs.push(a);
    }
    if addrs.is_empty() {
        return Err(Error::UnknownPeer(peer.to_string()));
    }
    let pin = paired.map(|p| p.fingerprint);
    let mut last_err = Error::NotConnected(peer.to_string());
    for addr in addrs {
        match dial_and_establish(inner, addr, pin).await {
            Ok(id) if id == peer => return inner.link(peer).ok_or(Error::NotConnected(id)),
            Ok(other) => last_err = Error::Protocol(format!("{addr} is {other}, not {peer}")),
            Err(e) => last_err = e,
        }
    }
    Err(last_err)
}

async fn dial_and_establish(inner: &Arc<Inner>, addr: SocketAddr, pin: Option<[u8; 32]>) -> Result<String> {
    let conn = transport::dial(&inner.endpoint, &inner.identity, addr, pin).await?;
    establish(inner.clone(), conn, true).await
}

const DUPLICATE: &[u8] = b"duplicate";

fn closed_as_duplicate(conn: &Connection) -> bool {
    matches!(conn.close_reason(), Some(quinn::ConnectionError::ApplicationClosed(c)) if &c.reason[..] == DUPLICATE)
}

/// Wait (event-driven) until a live link to `peer` exists.
async fn await_link(inner: &Arc<Inner>, peer: &str, timeout: Duration) -> bool {
    let mut rx = inner.events.subscribe();
    if inner.link(peer).is_some() {
        return true;
    }
    let wait = async {
        loop {
            match rx.recv().await {
                Ok(NexusEvent::Connected { device, .. }) if device.id == peer => return true,
                Err(broadcast::error::RecvError::Closed) => return false,
                _ => {}
            }
        }
    };
    tokio::time::timeout(timeout, wait).await.unwrap_or(false) || inner.link(peer).is_some()
}

async fn accept_loop(inner: Arc<Inner>) {
    while let Some(incoming) = inner.endpoint.accept().await {
        let inner = inner.clone();
        tokio::spawn(async move {
            match incoming.await {
                Ok(conn) => {
                    let addr = conn.remote_address();
                    if let Err(e) = establish(inner, conn, false).await {
                        warn!(%addr, "inbound connection rejected: {e}");
                    }
                }
                Err(e) => debug!("inbound handshake failed: {e}"),
            }
        });
    }
    debug!("accept loop ended");
}

async fn discovery_loop(inner: Arc<Inner>, mut rx: mpsc::UnboundedReceiver<DiscoveredEvent>) {
    while let Some(ev) = rx.recv().await {
        match ev {
            DiscoveredEvent::Found(peer) => {
                let changed = lock(&inner.discovered).insert(peer.id.clone(), peer.clone()).as_ref() != Some(&peer);
                if !changed {
                    continue;
                }
                // Auto-connect to paired peers. Only the smaller id dials to avoid duplicate
                // connections on discovery; `establish` dedupes any remaining race.
                let paired = inner.store.peer(&peer.id).ok().flatten().is_some();
                if paired && inner.me.id < peer.id && inner.link(&peer.id).is_none() {
                    let inner2 = inner.clone();
                    let id = peer.id.clone();
                    tokio::spawn(async move {
                        if let Err(e) = ensure_link(&inner2, &id).await {
                            debug!(peer = %id, "auto-connect failed: {e}");
                        }
                    });
                }
                inner.emit(NexusEvent::PeerDiscovered(peer));
            }
            DiscoveredEvent::Lost(id) => {
                if lock(&inner.discovered).remove(&id).is_some() {
                    inner.emit(NexusEvent::PeerLost { id });
                }
            }
        }
    }
}

/// Exchange `Hello`, authenticate the peer against the store, register the link and spawn its
/// reader/writer tasks. Returns the peer's device id.
async fn establish(inner: Arc<Inner>, conn: Connection, dialed: bool) -> Result<String> {
    let addr = conn.remote_address();
    let peer_fp = transport::peer_fingerprint(&conn)?;
    let hello = inner.envelope(Payload::Hello(Hello { device: Some(inner.me.clone()), protocol_version: PROTOCOL_VERSION }));

    let handshake = async {
        let (mut w, mut r) = if dialed {
            let (s, rcv) = conn.open_bi().await?;
            let (mut w, r) = transport::framed(s, rcv);
            transport::write_envelope(&mut w, &hello).await?;
            (w, r)
        } else {
            let (s, rcv) = conn.accept_bi().await?;
            transport::framed(s, rcv)
        };
        let first = transport::read_envelope(&mut r)
            .await?
            .ok_or_else(|| Error::Protocol("stream closed before hello".into()))?;
        if !dialed {
            transport::write_envelope(&mut w, &hello).await?;
        }
        Ok::<_, Error>((w, r, first))
    };
    let expected_id = transport::device_id(&peer_fp);
    let (mut writer, mut reader, first) = match tokio::time::timeout(HANDSHAKE_TIMEOUT, handshake).await {
        Ok(Ok(v)) => v,
        res => {
            // Both sides dialed at once and the peer kept the other connection: not an error.
            if closed_as_duplicate(&conn) && await_link(&inner, &expected_id, HANDSHAKE_TIMEOUT).await {
                return Ok(expected_id);
            }
            return Err(res.map_err(|_| Error::Timeout)?.err().unwrap_or(Error::Timeout));
        }
    };

    let device = match first.payload {
        Some(Payload::Hello(h)) => h.device.ok_or_else(|| Error::Protocol("hello without device".into()))?,
        _ => return Err(Error::Protocol("first message was not hello".into())),
    };
    let reject = |why: &str| {
        conn.close(1u32.into(), why.as_bytes());
        Err(Error::Protocol(why.to_string()))
    };
    if device.id != expected_id {
        return reject("device id does not match certificate");
    }
    if device.id == inner.me.id {
        return reject("connected to self");
    }
    let paired = match inner.store.peer(&device.id)? {
        Some(p) if p.fingerprint != peer_fp => return reject("certificate does not match pinned fingerprint"),
        Some(_) => true,
        None => false,
    };

    let peer_id = device.id.clone();
    let (tx, mut rx) = mpsc::unbounded_channel::<Envelope>();
    let paired_flag = Arc::new(AtomicBool::new(paired));
    let link = PeerLink {
        conn: conn.clone(),
        tx,
        info: device.clone(),
        fp: peer_fp,
        paired: paired_flag.clone(),
        dialed_by_me: dialed,
    };

    // Dedupe simultaneous connections: keep the one dialed by the smaller device id.
    {
        let mut peers = lock(&inner.peers);
        if let Some(existing) = peers.get(&peer_id).filter(|l| l.alive()) {
            let preferred_dialer_is_me = inner.me.id < peer_id;
            if existing.dialed_by_me == preferred_dialer_is_me && dialed != preferred_dialer_is_me {
                drop(peers);
                conn.close(0u32.into(), DUPLICATE);
                return Ok(peer_id);
            }
            existing.conn.close(0u32.into(), DUPLICATE);
        }
        peers.insert(peer_id.clone(), link);
    }
    if paired {
        let _ = inner.store.set_last_addr(&peer_id, &addr.to_string());
    }

    // Writer: drains the link's queue onto the control stream.
    tokio::spawn(async move {
        while let Some(env) = rx.recv().await {
            if let Err(e) = transport::write_envelope(&mut writer, &env).await {
                debug!("write failed: {e}");
                break;
            }
        }
    });

    // Reader: dispatches every inbound envelope, then cleans up on close.
    let stable = conn.stable_id();
    let inner2 = inner.clone();
    let id2 = peer_id.clone();
    tokio::spawn(async move {
        loop {
            match transport::read_envelope(&mut reader).await {
                Ok(Some(env)) => handle(&inner2, &id2, env),
                Ok(None) => break,
                Err(e) => {
                    debug!(peer = %id2, "read ended: {e}");
                    break;
                }
            }
        }
        let removed = {
            let mut peers = lock(&inner2.peers);
            match peers.get(&id2) {
                Some(l) if l.conn.stable_id() == stable => peers.remove(&id2).is_some(),
                _ => false,
            }
        };
        if removed {
            if let Some(p) = lock(&inner2.pending_init).remove(&id2) {
                let _ = p.done.send(Err(Error::NotConnected(id2.clone())));
            }
            lock(&inner2.pending_resp).remove(&id2);
            files::on_disconnected(&inner2, &id2);
            inner2.emit(NexusEvent::Disconnected { id: id2 });
        }
    });

    // File data arrives on uni streams (accepted only once the peer is paired).
    tokio::spawn(files::accept_streams(inner.clone(), conn.clone(), peer_id.clone(), paired_flag));

    inner.emit(NexusEvent::Connected { device, paired, addr });
    if paired {
        on_paired_link(&inner, &peer_id);
    }
    Ok(peer_id)
}

/// A paired link is up: share our status and resume interrupted transfers.
fn on_paired_link(inner: &Arc<Inner>, peer: &str) {
    let _ = inner.send_raw(peer, Payload::Status(inner.status()));
    files::on_connected(inner, peer);
}

fn on_status(inner: &Arc<Inner>, from: &str, st: DeviceStatus) {
    lock(&inner.peer_status).insert(from.to_string(), st);
    let applied = {
        let mut d = lock(&inner.dnd);
        if d.sync && st.dnd_sync && st.dnd_changed_at_ms > d.changed_at_ms {
            // Adopt the peer's clock so the change is not bounced back as "newer".
            d.changed_at_ms = st.dnd_changed_at_ms;
            let changed = d.on != st.dnd;
            d.on = st.dnd;
            changed
        } else {
            false
        }
    };
    inner.emit(NexusEvent::PeerStatus { from: from.to_string(), status: st });
    if applied {
        inner.emit(NexusEvent::DndChanged { on: st.dnd, from: Some(from.to_string()) });
    }
}

fn handle(inner: &Arc<Inner>, from: &str, env: Envelope) {
    let Some(link) = inner.link(from) else { return };
    let Some(payload) = env.payload.clone() else { return };
    let paired = link.is_paired();

    match payload {
        Payload::Hello(_) => {}
        Payload::PairRequest(req) => on_pair_request(inner, &link, req),
        Payload::PairConfirm(c) => on_pair_confirm(inner, &link, c),
        Payload::Ping(p) => {
            let _ = inner.send_raw(
                from,
                Payload::Pong(Pong { nonce: p.nonce, ping_sent_at_us: p.sent_at_us, pong_sent_at_us: now_us() }),
            );
        }
        Payload::Pong(p) => {
            let rtt = Duration::from_micros(now_us().saturating_sub(p.ping_sent_at_us));
            if let Some(tx) = lock(&inner.pings).remove(&p.nonce) {
                let _ = tx.send(rtt);
            }
            inner.emit(NexusEvent::Pong { id: from.to_string(), rtt });
        }
        _ if !paired => warn!(peer = %from, "dropping message from unpaired peer"),
        Payload::Clipboard(update) => on_clipboard(inner, from, update),
        Payload::Notification(n) => {
            // A TV never shows notifications, even if a peer sends one anyway.
            if inner.me.kind != DeviceKind::Tv as i32 {
                inner.emit(NexusEvent::Notification { from: from.to_string(), notification: n })
            }
        }
        Payload::NotificationAction(action) => {
            inner.emit(NexusEvent::NotificationAction { from: from.to_string(), action })
        }
        Payload::Status(st) => on_status(inner, from, st),
        Payload::FileOffer(o) => files::on_offer(inner, from, o),
        Payload::FileAck(a) => files::on_ack(inner, from, a),
        Payload::FileChunk(_) => debug!(peer = %from, "FileChunk on the control stream ignored (data uses uni streams)"),
        _ => inner.emit(NexusEvent::Message { from: from.to_string(), envelope: env }),
    }
}

fn on_clipboard(inner: &Arc<Inner>, from: &str, update: ClipboardUpdate) {
    if let Some(content) = inner.clipboard.apply_remote_content(&update) {
        if let Some(p) = &inner.provider {
            if let Err(e) = p.set(&content) {
                inner.emit(NexusEvent::Error { message: format!("clipboard write failed: {e}") });
            }
        }
        inner.emit(NexusEvent::ClipboardChanged { from: from.to_string(), update });
    }
}

fn confirm(inner: &Inner, spake_msg: Vec<u8>, mac: Vec<u8>, ok: bool, error: &str) -> Payload {
    Payload::PairConfirm(PairConfirm {
        device: Some(inner.me.clone()),
        spake_msg,
        mac,
        ok,
        error: error.to_string(),
    })
}

fn mark_paired(inner: &Arc<Inner>, link: &PeerLink, keys: &PairingKeys) -> Result<PairedDevice> {
    let dev = PairedDevice {
        id: link.info.id.clone(),
        name: link.info.name.clone(),
        kind: DeviceKind::try_from(link.info.kind).unwrap_or(DeviceKind::Unspecified),
        fingerprint: link.fp,
        pin_key: keys.pin,
        paired_at_ms: now_ms(),
        last_addr: Some(link.conn.remote_address().to_string()),
    };
    inner.store.upsert_peer(&dev)?;
    link.paired.store(true, Ordering::Release);
    inner.emit(NexusEvent::Paired(dev.clone()));
    Ok(dev)
}

/// Responder, step 1: run SPAKE2 side B with the armed code and answer with our MAC.
fn on_pair_request(inner: &Arc<Inner>, link: &PeerLink, req: PairRequest) {
    let peer = link.info.id.clone();
    inner.emit(NexusEvent::PairingRequested { device: link.info.clone() });
    let code = lock(&inner.armed).as_mut().and_then(|a| a.take_attempt());
    let Some(code) = code else {
        let _ = inner.send_raw(&peer, confirm(inner, vec![], vec![], false, "no pairing code is armed on this device"));
        inner.emit(NexusEvent::PairingFailed { id: peer, reason: "request without an armed code".into() });
        return;
    };
    let (ex, msg_b) = Exchange::start(Role::Responder, &code, &peer, &inner.me.id);
    let keys = match ex.finish(&req.spake_msg) {
        Ok(k) => k,
        Err(e) => {
            let _ = inner.send_raw(&peer, confirm(inner, vec![], vec![], false, "malformed pairing message"));
            inner.emit(NexusEvent::PairingFailed { id: peer, reason: e.to_string() });
            return;
        }
    };
    let fps = (link.fp, inner.fp); // (initiator, responder) as seen by our TLS stack
    let mac_r = pairing::confirm_mac(&keys, Role::Responder, &fps.0, &fps.1);
    lock(&inner.pending_resp).insert(peer.clone(), PendingResp { keys, mac_i_expected_fp: fps });
    let _ = inner.send_raw(&peer, confirm(inner, msg_b, mac_r.to_vec(), true, ""));
}

fn on_pair_confirm(inner: &Arc<Inner>, link: &PeerLink, c: PairConfirm) {
    let peer = link.info.id.clone();

    // Initiator side.
    let pending = lock(&inner.pending_init).remove(&peer);
    if let Some(mut p) = pending {
        let fail = |p: PendingInit, reason: String| {
            inner.emit(NexusEvent::PairingFailed { id: peer.clone(), reason: reason.clone() });
            let _ = p.done.send(Err(Error::Pairing(reason)));
        };
        if !c.ok {
            return fail(p, if c.error.is_empty() { "rejected by peer".into() } else { c.error });
        }
        match p.state.take() {
            Some(InitState::AwaitResponse(ex)) => {
                let keys = match ex.finish(&c.spake_msg) {
                    Ok(k) => k,
                    Err(e) => return fail(p, e.to_string()),
                };
                let (fp_i, fp_r) = (inner.fp, link.fp);
                if let Err(e) = pairing::verify_mac(&keys, Role::Responder, &fp_i, &fp_r, &c.mac) {
                    let _ = inner.send_raw(&peer, confirm(inner, vec![], vec![], false, "confirmation failed"));
                    return fail(p, e.to_string());
                }
                let mac_i = pairing::confirm_mac(&keys, Role::Initiator, &fp_i, &fp_r);
                p.state = Some(InitState::AwaitAck { keys });
                lock(&inner.pending_init).insert(peer.clone(), p);
                let _ = inner.send_raw(&peer, confirm(inner, vec![], mac_i.to_vec(), true, ""));
            }
            Some(InitState::AwaitAck { keys }) => match mark_paired(inner, link, &keys) {
                Ok(dev) => {
                    let _ = inner.send_raw(&peer, Payload::Status(inner.status()));
                    let _ = p.done.send(Ok(dev));
                }
                Err(e) => fail(p, e.to_string()),
            },
            None => {}
        }
        return;
    }

    // Responder side, step 2: verify the initiator's MAC, pin, and acknowledge.
    let pending = lock(&inner.pending_resp).remove(&peer);
    let Some(r) = pending else {
        debug!(peer = %peer, "unexpected PairConfirm");
        return;
    };
    if !c.ok {
        inner.emit(NexusEvent::PairingFailed { id: peer, reason: c.error });
        return;
    }
    let (fp_i, fp_r) = r.mac_i_expected_fp;
    match pairing::verify_mac(&r.keys, Role::Initiator, &fp_i, &fp_r, &c.mac) {
        Ok(()) => match mark_paired(inner, link, &r.keys) {
            Ok(_) => {
                lock(&inner.armed).take(); // one code, one pairing
                let _ = inner.send_raw(&peer, confirm(inner, vec![], vec![], true, ""));
                // After the confirm, so the initiator is paired when it reads this.
                let _ = inner.send_raw(&peer, Payload::Status(inner.status()));
            }
            Err(e) => {
                let _ = inner.send_raw(&peer, confirm(inner, vec![], vec![], false, "store failure"));
                inner.emit(NexusEvent::PairingFailed { id: peer, reason: e.to_string() });
            }
        },
        Err(e) => {
            let _ = inner.send_raw(&peer, confirm(inner, vec![], vec![], false, "confirmation failed"));
            inner.emit(NexusEvent::PairingFailed { id: peer, reason: e.to_string() });
        }
    }
}
