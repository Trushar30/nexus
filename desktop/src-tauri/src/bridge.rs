//! The UI contract (`desktop/ui/src/lib/bridge.ts`) on the Rust side.
//!
//! The UI thinks in four fixed device slots (`mac`, `hp`, `phone`, `tv`); the core thinks
//! in certificate-derived hex ids. This module owns that mapping plus the small amount of
//! derived state the core does not keep (latency samples, activity feed, toggles).
//! Everything here is updated from core events; nothing polls.

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use nexus_core::{DeviceKind, Node};
use serde::{Deserialize, Serialize};

// ---------- wire types (camelCase, mirror bridge.ts) ----------

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Device {
    pub id: &'static str,
    pub name: String,
    pub short: &'static str,
    pub kind: &'static str,
    pub os: &'static str,
    pub status: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub role: Option<&'static str>,
    pub latency_ms: u32,
    pub battery: Option<u8>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Route {
    pub id: String,
    pub from: &'static str,
    pub to: &'static str,
    pub kind: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fps: Option<u32>,
    pub active: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MeshStats {
    pub latency_ms: u32,
    pub latency_history: Vec<u32>,
    pub fps: u32,
}

#[derive(Debug, Clone, Serialize)]
pub struct ActivityItem {
    pub id: String,
    pub kind: &'static str,
    pub text: String,
    pub at: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Insight {
    pub id: String,
    pub title: String,
    pub action_label: String,
    pub action: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct PhoneNotification {
    pub id: String,
    pub app: String,
    pub from: String,
    pub text: String,
}

/// One file transfer as the UI shows it (toasts, island, toast window).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Transfer {
    pub id: String,
    pub name: String,
    pub from: &'static str,
    pub to: &'static str,
    /// 0..1, from real byte counts.
    pub progress: f32,
    /// Finished (successfully or not); see `state`.
    pub done: bool,
    /// "in" (to this device) or "out".
    pub direction: &'static str,
    /// offered (incoming, waiting for accept) | waiting (outgoing, waiting for accept) |
    /// active | paused (connection dropped, resumes on reconnect) | done | failed
    pub state: &'static str,
    pub bytes: u64,
    pub total: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// Where an incoming file was saved.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// Display name of the other device.
    pub peer_name: String,
}

impl Transfer {
    pub fn set_bytes(&mut self, bytes: u64) {
        self.bytes = bytes.min(self.total);
        self.progress = if self.total == 0 { 1.0 } else { (self.bytes as f64 / self.total as f64) as f32 };
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Profile {
    pub name: String,
    pub this_device: &'static str,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileMeta {
    pub name: String,
    pub size: u64,
    /// Absolute path (Tauri drag-drop / native picker). Browser drops have none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
}

/// Raw view of a core peer for pairing UIs (not part of bridge.ts yet).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PeerInfo {
    pub id: String,
    pub name: String,
    pub slot: Option<&'static str>,
    pub paired: bool,
    pub connected: bool,
    pub addrs: Vec<String>,
    pub latency_ms: Option<u32>,
}

// ---------- slots ----------

pub const SLOTS: [&str; 4] = ["mac", "hp", "phone", "tv"];

pub fn slot_of(kind: DeviceKind) -> Option<&'static str> {
    match kind {
        DeviceKind::Mac => Some("mac"),
        DeviceKind::Windows => Some("hp"),
        DeviceKind::Phone => Some("phone"),
        DeviceKind::Tv => Some("tv"),
        DeviceKind::Unspecified => None,
    }
}

pub fn slot_of_i32(kind: i32) -> Option<&'static str> {
    slot_of(DeviceKind::try_from(kind).unwrap_or(DeviceKind::Unspecified))
}

/// (short, ui kind, os, placeholder name) for a slot.
fn slot_meta(slot: &str) -> (&'static str, &'static str, &'static str, &'static str) {
    match slot {
        "mac" => ("Mac", "laptop", "macos", "MacBook"),
        "hp" => ("HP", "laptop", "windows", "Windows laptop"),
        "phone" => ("Phone", "phone", "android", "Phone"),
        _ => ("TV", "tv", "androidtv", "Android TV"),
    }
}

pub fn short_of(slot: &str) -> &'static str {
    slot_meta(slot).0
}

/// Normalise a slot string coming from the UI.
pub fn parse_slot(s: &str) -> Option<&'static str> {
    SLOTS.iter().copied().find(|x| *x == s)
}

// ---------- derived state ----------

const HISTORY_LEN: usize = 14;
const ACTIVITY_LEN: usize = 50;

#[derive(Default)]
pub struct Model {
    /// Last measured RTT per core peer id, in ms (from Pong events).
    pub rtt_ms: HashMap<String, u32>,
    pub latency_history: VecDeque<u32>,
    pub activity: VecDeque<ActivityItem>,
    /// notification id -> core peer id that posted it (for inline replies).
    pub notification_from: HashMap<String, String>,
    pub toggles: HashMap<String, bool>,
    pub dismissed_insights: Vec<String>,
    /// Live and recently finished transfers by id (finished ones are pruned).
    pub transfers: HashMap<String, Transfer>,
}

/// Finished transfers kept for late-opening windows.
const FINISHED_KEEP: usize = 20;

impl Model {
    pub fn push_latency(&mut self, peer: &str, ms: u32) {
        self.rtt_ms.insert(peer.to_string(), ms);
        if self.latency_history.len() == HISTORY_LEN {
            self.latency_history.pop_front();
        }
        self.latency_history.push_back(ms);
    }

    /// Insert or replace a transfer, pruning old finished ones.
    pub fn put_transfer(&mut self, t: Transfer) {
        self.transfers.insert(t.id.clone(), t);
        let mut finished: Vec<String> = self.transfers.values().filter(|t| t.done).map(|t| t.id.clone()).collect();
        if finished.len() > FINISHED_KEEP {
            finished.sort();
            let excess = finished.len() - FINISHED_KEEP;
            for id in finished.into_iter().take(excess) {
                self.transfers.remove(&id);
            }
        }
    }

    pub fn push_activity(&mut self, kind: &'static str, text: String) -> ActivityItem {
        let item = ActivityItem { id: uid(), kind, text, at: now_ms() };
        if self.activity.len() == ACTIVITY_LEN {
            self.activity.pop_back();
        }
        self.activity.push_front(item.clone());
        item
    }
}

/// Shared app state: the running core node plus the derived model.
pub struct Nexus {
    pub node: Node,
    pub model: Mutex<Model>,
    /// Clipboard sync on/off (the `clipboard` toggle); gates both directions.
    pub clipboard_on: Arc<AtomicBool>,
    pub clipboard: Arc<dyn nexus_core::clipboard::ClipboardProvider>,
    pub user_name: String,
    /// Clipboard watcher (set once at startup; absent in tests).
    pub watcher: std::sync::OnceLock<crate::clipboard::Watcher>,
}

pub fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

impl Nexus {
    pub fn this_slot(&self) -> &'static str {
        slot_of_i32(self.node.info().kind).unwrap_or("mac")
    }

    /// DND lives in the core (synced with peers).
    pub fn dnd(&self) -> bool {
        self.node.dnd()
    }

    /// Current toggle states for the quick panel.
    pub fn toggles(&self) -> HashMap<String, bool> {
        let mut t = lock(&self.model).toggles.clone();
        t.insert("dnd".into(), self.node.dnd());
        t.insert("clipboard".into(), self.clipboard_enabled());
        t
    }

    /// Paired peers with a live connection.
    pub fn paired_connected(&self) -> usize {
        self.node.connected().into_iter().filter(|(_, paired)| *paired).count()
    }

    pub fn clipboard_enabled(&self) -> bool {
        self.clipboard_on.load(Ordering::Acquire)
    }

    pub fn profile(&self) -> Profile {
        Profile { name: self.user_name.clone(), this_device: self.this_slot() }
    }

    /// Every peer the core knows about: paired (store), connected and discovered (mDNS).
    pub fn peers(&self) -> Vec<PeerInfo> {
        let model = lock(&self.model);
        let mut out: HashMap<String, PeerInfo> = HashMap::new();
        let connected: HashMap<String, bool> =
            self.node.connected().into_iter().map(|(d, paired)| (d.id, paired)).collect();
        for p in self.node.paired_devices().unwrap_or_default() {
            out.insert(
                p.id.clone(),
                PeerInfo {
                    connected: connected.contains_key(&p.id),
                    latency_ms: model.rtt_ms.get(&p.id).copied(),
                    id: p.id,
                    name: p.name,
                    slot: slot_of(p.kind),
                    paired: true,
                    addrs: p.last_addr.into_iter().collect(),
                },
            );
        }
        for (info, paired) in self.node.connected() {
            out.entry(info.id.clone()).or_insert_with(|| PeerInfo {
                latency_ms: model.rtt_ms.get(&info.id).copied(),
                slot: slot_of_i32(info.kind),
                id: info.id,
                name: info.name,
                paired,
                connected: true,
                addrs: vec![],
            });
        }
        for d in self.node.discovered() {
            let e = out.entry(d.id.clone()).or_insert_with(|| PeerInfo {
                id: d.id.clone(),
                name: d.name.clone(),
                slot: slot_of(d.kind),
                paired: false,
                connected: false,
                addrs: vec![],
                latency_ms: None,
            });
            for a in &d.addrs {
                let s = a.to_string();
                if !e.addrs.contains(&s) {
                    e.addrs.push(s);
                }
            }
        }
        let mut v: Vec<PeerInfo> = out.into_values().collect();
        v.sort_by(|a, b| a.name.cmp(&b.name));
        v
    }

    /// Resolve a UI slot or a raw core id to the best core peer id.
    /// Preference: connected+paired > paired > connected > discovered.
    pub fn resolve(&self, slot_or_id: &str) -> Option<PeerInfo> {
        let peers = self.peers();
        if let Some(p) = peers.iter().find(|p| p.id == slot_or_id) {
            return Some(p.clone());
        }
        let slot = parse_slot(slot_or_id)?;
        peers
            .into_iter()
            .filter(|p| p.slot == Some(slot))
            .max_by_key(|p| (p.connected && p.paired, p.paired, p.connected))
    }

    /// The four UI device cards. Slots with no known device show as offline placeholders
    /// so the mesh layout (built for four nodes) stays intact.
    pub fn devices(&self) -> Vec<Device> {
        let me = self.node.info();
        let my_slot = self.this_slot();
        let peers = self.peers();
        SLOTS
            .iter()
            .map(|&slot| {
                let (short, kind, os, placeholder) = slot_meta(slot);
                let base = Device {
                    id: slot,
                    name: placeholder.to_string(),
                    short,
                    kind,
                    os,
                    status: "offline",
                    role: None,
                    latency_ms: 0,
                    // TODO(battery): no battery source yet (local: IOKit / GetSystemPowerStatus;
                    // remote: needs a status message in the protocol).
                    battery: None,
                };
                if slot == my_slot {
                    return Device { name: me.name.clone(), status: "live", role: Some("master"), ..base };
                }
                let best = peers
                    .iter()
                    .filter(|p| p.slot == Some(slot))
                    .max_by_key(|p| (p.connected && p.paired, p.paired, p.connected));
                match best {
                    Some(p) => Device {
                        name: p.name.clone(),
                        // live: paired + connected; idle: paired but not reachable right now;
                        // ready: seen on the network, can be paired.
                        status: match (p.paired, p.connected) {
                            (true, true) => "live",
                            (true, false) => "idle",
                            (false, _) => "ready",
                        },
                        latency_ms: p.latency_ms.unwrap_or(0),
                        ..base
                    },
                    None => base,
                }
            })
            .collect()
    }

    /// No screen/input routes exist before Phase 2-4.
    pub fn routes(&self) -> Vec<Route> {
        // TODO(P2-P4): extend / cast / control routes once those engines exist.
        Vec::new()
    }

    pub fn stats(&self) -> MeshStats {
        let model = lock(&self.model);
        let live: Vec<u32> =
            self.node.connected().into_iter().filter_map(|(d, _)| model.rtt_ms.get(&d.id).copied()).collect();
        let latency_ms = if live.is_empty() { 0 } else { live.iter().sum::<u32>() / live.len() as u32 };
        MeshStats {
            latency_ms,
            latency_history: model.latency_history.iter().copied().collect(),
            // TODO(P3/P4): real frame rate from the screen stream; 0 = nothing streaming.
            fps: 0,
        }
    }

    pub fn activity(&self, n: usize) -> Vec<ActivityItem> {
        lock(&self.model).activity.iter().take(n).cloned().collect()
    }

    pub fn insights(&self) -> Vec<Insight> {
        // TODO(P5): Nex insight engine. Until then no insights are invented.
        Vec::new()
    }

    pub fn name_of(&self, peer_id: &str) -> String {
        self.peers()
            .into_iter()
            .find(|p| p.id == peer_id)
            .map(|p| p.slot.map(short_of).map(str::to_string).unwrap_or(p.name))
            .unwrap_or_else(|| peer_id.chars().take(8).collect())
    }
}

pub fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

pub fn uid() -> String {
    format!("{:012x}", rand::random::<u64>() & 0xffff_ffff_ffff)
}

#[cfg(test)]
mod tests {
    //! The UI model backed by two real core nodes over loopback QUIC (no mDNS).
    use super::*;
    use nexus_core::clipboard::MemoryClipboard;
    use nexus_core::{NexusEvent, NodeConfig};
    use std::time::Duration;

    async fn node(name: &str, kind: DeviceKind, dir: &std::path::Path) -> Node {
        let mut c = NodeConfig::new(name, kind, dir.join(name));
        c.download_dir = dir.join(name).join("Downloads");
        c.discovery = false;
        c.listen = "127.0.0.1:0".parse().unwrap();
        c.clipboard = Some(Arc::new(MemoryClipboard::default()));
        Node::start(c).await.unwrap()
    }

    async fn wait_for<F: Fn(&NexusEvent) -> bool>(rx: &mut tokio::sync::broadcast::Receiver<NexusEvent>, f: F) {
        tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                if let Ok(ev) = rx.recv().await {
                    if f(&ev) {
                        return;
                    }
                }
            }
        })
        .await
        .expect("event not received");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn ui_model_tracks_real_pairing_clipboard_and_send() {
        let dir = tempfile::tempdir().unwrap();
        let mac = node("MacBook Air", DeviceKind::Mac, dir.path()).await;
        let hp = node("HP Laptop", DeviceKind::Windows, dir.path()).await;
        let clip = Arc::new(MemoryClipboard::default());
        let nx = Nexus {
            node: mac.clone(),
            model: Mutex::new(Model::default()),
            clipboard_on: Arc::new(AtomicBool::new(true)),
            clipboard: clip.clone(),
            user_name: "Rush".into(),
            watcher: Default::default(),
        };

        // Before pairing: this Mac is live, the others are offline placeholders.
        let d = nx.devices();
        assert_eq!(d.iter().map(|d| d.id).collect::<Vec<_>>(), SLOTS);
        assert_eq!(d[0].status, "live");
        assert_eq!(d[0].name, "MacBook Air");
        assert!(d[1..].iter().all(|d| d.status == "offline"));
        assert_eq!(nx.profile().this_device, "mac");

        // Connect without pairing: the HP slot becomes "ready".
        let hp_id = mac.connect(hp.local_addr().unwrap()).await.unwrap();
        assert_eq!(hp_id, hp.id());
        assert_eq!(nx.devices()[1].status, "ready");
        assert_eq!(nx.resolve("hp").unwrap().id, hp_id);

        // Pair with the code the HP shows: the HP slot becomes "live".
        let code = hp.arm_pairing();
        mac.pair_with(&hp_id, &code).await.unwrap();
        let d = nx.devices();
        assert_eq!(d[1].status, "live");
        assert_eq!(d[1].name, "HP Laptop");
        let rtt = mac.ping(&hp_id).await.unwrap();
        lock(&nx.model).push_latency(&hp_id, rtt.as_millis().max(1) as u32);
        assert!(nx.devices()[1].latency_ms >= 1);
        assert!(nx.stats().latency_ms >= 1);
        assert_eq!(nx.stats().fps, 0);

        // Clipboard: local text reaches the paired HP.
        let mut hp_events = hp.events();
        assert_eq!(nx.node.clipboard_changed("hello from the mac"), 1);
        wait_for(
            &mut hp_events,
            |e| matches!(e, NexusEvent::ClipboardChanged { update, .. } if update.text == "hello from the mac"),
        )
        .await;

        // Send: a real file offer reaches the HP as FileOffered; accepted, it lands in the
        // HP's download dir, verified.
        let src = dir.path().join("report.pdf");
        std::fs::write(&src, vec![42u8; 300_000]).unwrap();
        let info = nx.node.send_file(&hp_id, &src).await.unwrap();
        wait_for(&mut hp_events, |e| matches!(e, NexusEvent::FileOffered(i) if i.name == "report.pdf")).await;
        hp.accept_file(&info.id).unwrap();
        wait_for(&mut hp_events, |e| matches!(e, NexusEvent::FileCompleted { path: Some(_), .. })).await;
        assert_eq!(std::fs::read(hp.download_dir().join("report.pdf")).unwrap(), vec![42u8; 300_000]);

        // DND is the core's and shows in the toggles.
        assert!(!nx.toggles()["dnd"]);
        nx.node.set_dnd(true);
        assert!(nx.dnd() && nx.toggles()["dnd"]);
        assert_eq!(nx.paired_connected(), 1);

        // Unpair: the slot drops back (paired record gone, connection closed).
        assert!(mac.unpair(&hp_id).unwrap());
        assert_ne!(nx.devices()[1].status, "live");

        mac.shutdown();
        hp.shutdown();
    }

    #[test]
    fn transfer_progress_and_pruning() {
        let mut t = Transfer {
            id: "a".into(),
            name: "x".into(),
            from: "mac",
            to: "hp",
            progress: 0.0,
            done: false,
            direction: "out",
            state: "active",
            bytes: 0,
            total: 200,
            error: None,
            path: None,
            peer_name: "HP".into(),
        };
        t.set_bytes(50);
        assert_eq!((t.bytes, t.progress), (50, 0.25));
        t.set_bytes(500);
        assert_eq!((t.bytes, t.progress), (200, 1.0));
        let mut empty = Transfer { total: 0, ..t.clone() };
        empty.set_bytes(0);
        assert_eq!(empty.progress, 1.0);

        let mut m = Model::default();
        m.put_transfer(Transfer { id: "live".into(), done: false, ..t.clone() });
        for i in 0..30 {
            m.put_transfer(Transfer { id: format!("done-{i:02}"), done: true, ..t.clone() });
        }
        assert_eq!(m.transfers.values().filter(|t| t.done).count(), FINISHED_KEEP);
        assert!(m.transfers.contains_key("live"), "live transfers are never pruned");
    }
}
