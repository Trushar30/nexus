//! File transfer: chunked, resumable, SHA-256 verified, over dedicated QUIC uni streams.
//!
//! Control messages (`FileOffer`, `FileAck`) travel on the peer's control stream; the bytes
//! travel on a fresh unidirectional QUIC stream per attempt, so a large file never blocks
//! clipboard, pings or notifications.
//!
//! ```text
//! sender                                   receiver
//!   FileOffer{id, name, size, sha256}  ──►   FileOffered event (UI: accept / decline)
//!                                       ◄──  FileAck{accepted, received_bytes = offset}
//!   uni stream: [len][Envelope{FileChunk{id, offset}}][raw bytes offset..size]  ──►
//!                                       ◄──  FileAck{progress, received_bytes}   (≈10/s)
//!                                            sha256(whole file) == offer.sha256 ?
//!                                       ◄──  FileAck{done}  /  FileAck{accepted=false, error}
//! ```
//!
//! **Resume.** The receiver writes into `<download_dir>/.partial/<id>.part`. If the
//! connection drops, both sides mark the transfer interrupted. When the peer reconnects the
//! sender re-offers the same id; the receiver recognises it, answers with the length of its
//! partial file (no second prompt) and the sender streams from that offset. A receiver that
//! restarted prompts again and still resumes from the partial file. The whole file is
//! hashed once at the end, so a resumed file is verified exactly like a fresh one.
//!
//! No timers: progress is reported from the read loop (at most every 100 ms), and resume is
//! triggered by the `Connected` event.

use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use quinn::{Connection, RecvStream};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};
use tracing::{debug, warn};

use crate::error::{Error, Result};
use crate::events::NexusEvent;
use crate::node::{lock, Inner};
use crate::proto::{envelope::Payload, Envelope, FileAck, FileChunk, FileOffer};
use crate::transport;

/// Bytes read from disk and written to the stream per iteration.
pub const CHUNK: usize = 256 * 1024;
/// Minimum interval between progress events / acks for one transfer.
pub const PROGRESS_EVERY: Duration = Duration::from_millis(100);
/// Largest header frame on a file stream.
const MAX_HEADER: usize = 64 * 1024;
/// A transfer that keeps failing without progress is given up after this many resumes.
const MAX_RESUMES: u32 = 50;
const PARTIAL_DIR: &str = ".partial";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Direction {
    Incoming,
    Outgoing,
}

impl Direction {
    pub fn as_str(self) -> &'static str {
        match self {
            Direction::Incoming => "in",
            Direction::Outgoing => "out",
        }
    }
}

/// What a UI needs to show a transfer.
#[derive(Debug, Clone, PartialEq)]
pub struct TransferInfo {
    pub id: String,
    /// The other device's id.
    pub peer: String,
    pub name: String,
    pub size: u64,
    pub mime: String,
    pub direction: Direction,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OutState {
    /// Offer sent, waiting for the receiver's accept (or resume) ack.
    Offered,
    Sending,
    Interrupted,
}

struct Outgoing {
    peer: String,
    path: PathBuf,
    offer: FileOffer,
    state: OutState,
    /// Bumped on every (re)start; a stream task stops when its generation is stale.
    gen: u64,
    /// Offset of the first resume (0 = never resumed).
    resumed_from: u64,
    resumes: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum InState {
    /// Waiting for the user to accept or decline.
    Offered,
    /// Accepted; bytes may be flowing.
    Receiving,
    /// Accepted, connection lost; resumes automatically on re-offer.
    Interrupted,
}

struct Incoming {
    peer: String,
    offer: FileOffer,
    state: InState,
    gen: u64,
    /// Offset the next stream must start at.
    offset: u64,
    resumed_from: u64,
}

/// Transfer bookkeeping owned by the node.
pub(crate) struct FileTransfers {
    pub(crate) download_dir: PathBuf,
    pub(crate) chunk_delay: Option<Duration>,
    out: std::sync::Mutex<HashMap<String, Outgoing>>,
    inc: std::sync::Mutex<HashMap<String, Incoming>>,
}

impl FileTransfers {
    pub(crate) fn new(download_dir: PathBuf, chunk_delay: Option<Duration>) -> Self {
        Self { download_dir, chunk_delay, out: Default::default(), inc: Default::default() }
    }

    fn partial_path(&self, id: &str) -> PathBuf {
        self.download_dir.join(PARTIAL_DIR).join(format!("{id}.part"))
    }
}

// ------------------------------------------------------------------------------------
// helpers
// ------------------------------------------------------------------------------------

/// `~/Downloads/Nexus` (or `%USERPROFILE%\Downloads\Nexus`).
pub fn default_download_dir() -> Option<PathBuf> {
    let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"))?;
    Some(PathBuf::from(home).join("Downloads").join("Nexus"))
}

pub fn new_transfer_id() -> String {
    hex::encode(rand::random::<[u8; 16]>())
}

/// Transfer ids become file names: only `[A-Za-z0-9_-]`, 1..=64 chars.
pub fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// A safe single path component from a peer-supplied name.
pub fn sanitize_name(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or("");
    let mut s: String = base
        .chars()
        .map(|c| if c.is_control() || matches!(c, ':' | '*' | '?' | '"' | '<' | '>' | '|') { '_' } else { c })
        .collect();
    s = s.trim().trim_start_matches('.').trim_end_matches(['.', ' ']).to_string();
    if s.chars().count() > 200 {
        s = s.chars().take(200).collect();
    }
    // Reserved device names on Windows.
    let stem = s.split('.').next().unwrap_or("").to_ascii_uppercase();
    let reserved = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || ((stem.starts_with("COM") || stem.starts_with("LPT")) && stem.len() == 4);
    if s.is_empty() || reserved {
        format!("file{}", if s.is_empty() { String::new() } else { format!("-{s}") })
    } else {
        s
    }
}

/// `dir/name`, or `dir/name (1).ext`, `dir/name (2).ext`, ... if taken.
pub fn unique_path(dir: &Path, name: &str) -> PathBuf {
    let first = dir.join(name);
    if !first.exists() {
        return first;
    }
    let (stem, ext) = match name.rfind('.') {
        Some(i) if i > 0 => (&name[..i], &name[i..]),
        _ => (name, ""),
    };
    (1..)
        .map(|n| dir.join(format!("{stem} ({n}){ext}")))
        .find(|p| !p.exists())
        .expect("unbounded search finds a free name")
}

pub fn guess_mime(name: &str) -> &'static str {
    let ext = name.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "heic" => "image/heic",
        "pdf" => "application/pdf",
        "zip" => "application/zip",
        "txt" | "md" => "text/plain",
        "mp4" => "video/mp4",
        "mov" => "video/quicktime",
        "mp3" => "audio/mpeg",
        _ => "application/octet-stream",
    }
}

/// Streaming SHA-256 of a file (blocking; call from `spawn_blocking`).
pub fn sha256_file(path: &Path) -> std::io::Result<[u8; 32]> {
    let mut f = std::fs::File::open(path)?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1024 * 1024];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(h.finalize().into())
}

async fn sha256_file_async(path: PathBuf) -> Result<[u8; 32]> {
    tokio::task::spawn_blocking(move || sha256_file(&path))
        .await
        .map_err(|e| Error::Protocol(format!("hash task: {e}")))?
        .map_err(Error::Io)
}

fn info_of(o: &FileOffer, peer: &str, direction: Direction) -> TransferInfo {
    TransferInfo {
        id: o.transfer_id.clone(),
        peer: peer.to_string(),
        name: o.name.clone(),
        size: o.size,
        mime: o.mime.clone(),
        direction,
    }
}

fn ack(id: &str, accepted: bool, received: u64) -> FileAck {
    FileAck { transfer_id: id.to_string(), accepted, received_bytes: received, ..Default::default() }
}

fn refuse(id: &str, error: &str) -> Payload {
    Payload::FileAck(FileAck { transfer_id: id.to_string(), error: error.to_string(), ..Default::default() })
}

// ------------------------------------------------------------------------------------
// sender
// ------------------------------------------------------------------------------------

/// Hash `path`, register the transfer and send the offer.
pub(crate) async fn send_file(inner: &Arc<Inner>, peer: &str, path: &Path) -> Result<TransferInfo> {
    let meta = tokio::fs::metadata(path).await?;
    if !meta.is_file() {
        return Err(Error::Protocol(format!("{} is not a file", path.display())));
    }
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "file".into());
    let sha = sha256_file_async(path.to_path_buf()).await?;
    let offer = FileOffer {
        transfer_id: new_transfer_id(),
        mime: guess_mime(&name).into(),
        name,
        size: meta.len(),
        sha256: sha.to_vec(),
    };
    let info = info_of(&offer, peer, Direction::Outgoing);
    lock(&inner.files.out).insert(
        offer.transfer_id.clone(),
        Outgoing {
            peer: peer.to_string(),
            path: path.to_path_buf(),
            offer: offer.clone(),
            state: OutState::Offered,
            gen: 0,
            resumed_from: 0,
            resumes: 0,
        },
    );
    if let Err(e) = inner.send_raw(peer, Payload::FileOffer(offer)) {
        // Not connected right now: keep it interrupted, it is offered on reconnect.
        if let Some(o) = lock(&inner.files.out).get_mut(&info.id) {
            o.state = OutState::Interrupted;
        }
        debug!(peer, "file offer queued until reconnect: {e}");
    }
    Ok(info)
}

/// Peer (re)connected: re-offer every interrupted outgoing transfer to it.
pub(crate) fn on_connected(inner: &Arc<Inner>, peer: &str) {
    let offers: Vec<FileOffer> = {
        let mut out = lock(&inner.files.out);
        out.values_mut()
            .filter(|o| o.peer == peer && o.state != OutState::Sending)
            .map(|o| {
                o.state = OutState::Offered;
                o.gen += 1;
                o.offer.clone()
            })
            .collect()
    };
    for offer in offers {
        debug!(peer, id = %offer.transfer_id, "re-offering interrupted transfer");
        let _ = inner.send_raw(peer, Payload::FileOffer(offer));
    }
}

/// Peer disconnected: every live transfer with it is interrupted.
pub(crate) fn on_disconnected(inner: &Arc<Inner>, peer: &str) {
    let mut evs = Vec::new();
    {
        let mut out = lock(&inner.files.out);
        for (id, o) in out.iter_mut().filter(|(_, o)| o.peer == peer) {
            if o.state != OutState::Interrupted {
                o.state = OutState::Interrupted;
                o.gen += 1;
                evs.push(NexusEvent::FileInterrupted {
                    id: id.clone(),
                    peer: peer.into(),
                    direction: Direction::Outgoing,
                    bytes: 0,
                });
            }
        }
    }
    {
        let mut inc = lock(&inner.files.inc);
        for (id, t) in inc.iter_mut().filter(|(_, t)| t.peer == peer) {
            if t.state == InState::Receiving {
                t.state = InState::Interrupted;
                t.gen += 1;
                let bytes = std::fs::metadata(inner.files.partial_path(id)).map(|m| m.len()).unwrap_or(0);
                evs.push(NexusEvent::FileInterrupted {
                    id: id.clone(),
                    peer: peer.into(),
                    direction: Direction::Incoming,
                    bytes,
                });
            }
        }
    }
    for ev in evs {
        inner.emit(ev);
    }
}

/// A `FileAck` from `from`: accept/resume, progress, completion or refusal.
pub(crate) fn on_ack(inner: &Arc<Inner>, from: &str, a: FileAck) {
    let id = a.transfer_id.clone();

    // Acks about our outgoing transfers.
    let mut out = lock(&inner.files.out);
    if let Some(o) = out.get_mut(&id).filter(|o| o.peer == from) {
        if !a.accepted {
            let o = out.remove(&id).expect("present");
            drop(out);
            let reason = if a.error.is_empty() { "declined".to_string() } else { a.error };
            inner.emit(NexusEvent::FileFailed { id, peer: o.peer, direction: Direction::Outgoing, reason });
            return;
        }
        if a.done {
            let o = out.remove(&id).expect("present");
            drop(out);
            inner.emit(NexusEvent::FileProgress {
                id: id.clone(),
                peer: o.peer.clone(),
                direction: Direction::Outgoing,
                bytes: o.offer.size,
                total: o.offer.size,
            });
            inner.emit(NexusEvent::FileCompleted {
                id,
                peer: o.peer,
                direction: Direction::Outgoing,
                path: None,
                resumed_from: o.resumed_from,
            });
            return;
        }
        if a.progress {
            if o.state == OutState::Sending {
                let ev = NexusEvent::FileProgress {
                    id,
                    peer: o.peer.clone(),
                    direction: Direction::Outgoing,
                    bytes: a.received_bytes.min(o.offer.size),
                    total: o.offer.size,
                };
                drop(out);
                inner.emit(ev);
            }
            return;
        }
        // Accept / resume.
        if o.state != OutState::Offered {
            debug!(%id, state = ?o.state, "ignoring accept in unexpected state");
            return;
        }
        if a.received_bytes > o.offer.size {
            let o = out.remove(&id).expect("present");
            drop(out);
            let _ = inner.send_raw(from, refuse(&id, "resume offset beyond end of file"));
            inner.emit(NexusEvent::FileFailed {
                id,
                peer: o.peer,
                direction: Direction::Outgoing,
                reason: "receiver asked for an offset past the end".into(),
            });
            return;
        }
        if a.received_bytes > 0 {
            o.resumes += 1;
            if o.resumed_from == 0 {
                o.resumed_from = a.received_bytes;
            }
        }
        if o.resumes > MAX_RESUMES {
            let o = out.remove(&id).expect("present");
            drop(out);
            let _ = inner.send_raw(from, refuse(&id, "too many interruptions"));
            inner.emit(NexusEvent::FileFailed {
                id,
                peer: o.peer,
                direction: Direction::Outgoing,
                reason: "too many interruptions".into(),
            });
            return;
        }
        o.state = OutState::Sending;
        o.gen += 1;
        let (gen, path, size, offset) = (o.gen, o.path.clone(), o.offer.size, a.received_bytes);
        drop(out);
        let Some(link) = inner.link(from) else {
            let _ = mark_out_interrupted(inner, &id, gen, offset);
            return;
        };
        let inner = inner.clone();
        let peer = from.to_string();
        tokio::spawn(async move {
            match stream_file(&inner, &link.conn, &id, &path, offset, size, gen).await {
                Ok(()) => debug!(%id, "file bytes sent, waiting for verification"),
                Err(e) => {
                    debug!(%id, "file stream ended early: {e}");
                    // The connection may have been replaced (dial race) rather than lost.
                    if mark_out_interrupted(&inner, &id, gen, offset) && inner.link(&peer).is_some() {
                        on_connected(&inner, &peer);
                    }
                }
            }
        });
        return;
    }
    drop(out);

    // A refusal about one of our incoming transfers: the sender cancelled.
    if !a.accepted {
        let removed = {
            let mut inc = lock(&inner.files.inc);
            match inc.get(&id) {
                Some(t) if t.peer == from => inc.remove(&id),
                _ => None,
            }
        };
        if removed.is_some() {
            let _ = std::fs::remove_file(inner.files.partial_path(&id));
            let reason = if a.error.is_empty() { "cancelled by sender".to_string() } else { a.error };
            inner.emit(NexusEvent::FileFailed { id, peer: from.into(), direction: Direction::Incoming, reason });
        }
    }
}

/// Returns whether this call moved the transfer to interrupted.
fn mark_out_interrupted(inner: &Arc<Inner>, id: &str, gen: u64, bytes: u64) -> bool {
    let peer = {
        let mut out = lock(&inner.files.out);
        match out.get_mut(id) {
            Some(o) if o.gen == gen && o.state == OutState::Sending => {
                o.state = OutState::Interrupted;
                Some(o.peer.clone())
            }
            _ => None,
        }
    };
    match peer {
        Some(peer) => {
            inner.emit(NexusEvent::FileInterrupted { id: id.into(), peer, direction: Direction::Outgoing, bytes });
            true
        }
        None => false,
    }
}

fn out_current(inner: &Inner, id: &str, gen: u64) -> bool {
    lock(&inner.files.out).get(id).is_some_and(|o| o.gen == gen && o.state == OutState::Sending)
}

/// Open a uni stream, write the header and the bytes `offset..size`.
async fn stream_file(
    inner: &Arc<Inner>,
    conn: &Connection,
    id: &str,
    path: &Path,
    offset: u64,
    size: u64,
    gen: u64,
) -> Result<()> {
    let mut send = conn.open_uni().await?;
    let header = Envelope {
        payload: Some(Payload::FileChunk(FileChunk { transfer_id: id.into(), offset, data: Vec::new() })),
        ..Default::default()
    };
    let h = transport::encode(&header);
    let io = |e: quinn::WriteError| Error::Io(std::io::Error::other(e));
    send.write_all(&(h.len() as u32).to_be_bytes()).await.map_err(io)?;
    send.write_all(&h).await.map_err(io)?;

    let mut file = tokio::fs::File::open(path).await?;
    file.seek(std::io::SeekFrom::Start(offset)).await?;
    let mut remaining = size - offset;
    let mut buf = vec![0u8; CHUNK];
    while remaining > 0 {
        if !out_current(inner, id, gen) {
            let _ = send.reset(0u32.into());
            return Err(Error::Closed);
        }
        let want = (remaining as usize).min(CHUNK);
        let n = file.read(&mut buf[..want]).await?;
        if n == 0 {
            let _ = send.reset(0u32.into());
            return Err(Error::Protocol("file shrank while sending".into()));
        }
        send.write_all(&buf[..n]).await.map_err(io)?;
        remaining -= n as u64;
        if let Some(d) = inner.files.chunk_delay {
            tokio::time::sleep(d).await;
        }
    }
    send.finish().map_err(|e| Error::Protocol(e.to_string()))?;
    // Wait until the peer has read everything (or the connection dies).
    let _ = send.stopped().await;
    Ok(())
}

// ------------------------------------------------------------------------------------
// receiver
// ------------------------------------------------------------------------------------

/// A `FileOffer` from `from`. New offers are surfaced to the UI; a re-offer of a transfer we
/// already accepted resumes it without asking again.
pub(crate) fn on_offer(inner: &Arc<Inner>, from: &str, o: FileOffer) {
    let id = o.transfer_id.clone();
    if !valid_id(&id) || o.sha256.len() != 32 {
        let _ = inner.send_raw(from, refuse(&id, "malformed offer"));
        return;
    }
    let resume = {
        let mut inc = lock(&inner.files.inc);
        match inc.get_mut(&id) {
            Some(t) if t.peer != from => {
                drop(inc);
                let _ = inner.send_raw(from, refuse(&id, "transfer id in use"));
                return;
            }
            Some(t) if t.state == InState::Offered => return, // duplicate, still waiting for the user
            Some(t) => {
                if t.offer.sha256 != o.sha256 || t.offer.size != o.size {
                    // Same id, different content: start over.
                    t.offer = o.clone();
                    let _ = std::fs::remove_file(inner.files.partial_path(&id));
                }
                true
            }
            None => {
                inc.insert(
                    id.clone(),
                    Incoming {
                        peer: from.into(),
                        offer: FileOffer { name: sanitize_name(&o.name), ..o.clone() },
                        state: InState::Offered,
                        gen: 0,
                        offset: 0,
                        resumed_from: 0,
                    },
                );
                false
            }
        }
    };
    if resume {
        if let Err(e) = start_receiving(inner, &id) {
            warn!(%id, "resume failed: {e}");
        }
    } else {
        let info = info_of(&FileOffer { name: sanitize_name(&o.name), ..o }, from, Direction::Incoming);
        inner.emit(NexusEvent::FileOffered(info));
    }
}

/// Accept (or resume) an incoming transfer: measure the partial file and ack its length.
pub(crate) fn start_receiving(inner: &Arc<Inner>, id: &str) -> Result<()> {
    let partial = inner.files.partial_path(id);
    let have = std::fs::metadata(&partial).map(|m| m.len()).unwrap_or(0);
    let (peer, offset) = {
        let mut inc = lock(&inner.files.inc);
        let t = inc.get_mut(id).ok_or_else(|| Error::Protocol(format!("no incoming transfer {id}")))?;
        let offset = if have <= t.offer.size { have } else { 0 };
        if offset > 0 && t.resumed_from == 0 {
            t.resumed_from = offset;
        }
        t.offset = offset;
        t.gen += 1;
        t.state = InState::Receiving;
        (t.peer.clone(), offset)
    };
    if let Err(e) = inner.send_raw(&peer, Payload::FileAck(ack(id, true, offset))) {
        // Accepted while the sender is away: resumes when it re-offers.
        if let Some(t) = lock(&inner.files.inc).get_mut(id) {
            t.state = InState::Interrupted;
        }
        return Err(e);
    }
    Ok(())
}

pub(crate) fn decline(inner: &Arc<Inner>, id: &str) -> Result<()> {
    let t = lock(&inner.files.inc).remove(id).ok_or_else(|| Error::Protocol(format!("no incoming transfer {id}")))?;
    let _ = std::fs::remove_file(inner.files.partial_path(id));
    let _ = inner.send_raw(&t.peer, refuse(id, "declined"));
    inner.emit(NexusEvent::FileFailed {
        id: id.into(),
        peer: t.peer,
        direction: Direction::Incoming,
        reason: "declined".into(),
    });
    Ok(())
}

/// Cancel a transfer in either direction. The partial file is deleted.
pub(crate) fn cancel(inner: &Arc<Inner>, id: &str) -> Result<()> {
    if let Some(o) = lock(&inner.files.out).remove(id) {
        let _ = inner.send_raw(&o.peer, refuse(id, "cancelled by sender"));
        inner.emit(NexusEvent::FileFailed {
            id: id.into(),
            peer: o.peer,
            direction: Direction::Outgoing,
            reason: "cancelled".into(),
        });
        return Ok(());
    }
    if let Some(t) = lock(&inner.files.inc).remove(id) {
        let _ = std::fs::remove_file(inner.files.partial_path(id));
        let _ = inner.send_raw(&t.peer, refuse(id, "cancelled by receiver"));
        inner.emit(NexusEvent::FileFailed {
            id: id.into(),
            peer: t.peer,
            direction: Direction::Incoming,
            reason: "cancelled".into(),
        });
        return Ok(());
    }
    Err(Error::Protocol(format!("no transfer {id}")))
}

/// Accept uni streams on a connection for as long as it lives.
pub(crate) async fn accept_streams(inner: Arc<Inner>, conn: Connection, peer: String, paired: Arc<std::sync::atomic::AtomicBool>) {
    while let Ok(recv) = conn.accept_uni().await {
        let mut recv = recv;
        if !paired.load(std::sync::atomic::Ordering::Acquire) {
            let _ = recv.stop(1u32.into());
            continue;
        }
        let inner = inner.clone();
        let peer = peer.clone();
        tokio::spawn(async move {
            if let Err(e) = receive_stream(&inner, &peer, recv).await {
                debug!(%peer, "file stream: {e}");
            }
        });
    }
}

fn in_current(inner: &Inner, id: &str, gen: u64) -> bool {
    lock(&inner.files.inc).get(id).is_some_and(|t| t.gen == gen && t.state == InState::Receiving)
}

async fn read_header(recv: &mut RecvStream) -> Result<FileChunk> {
    let mut len = [0u8; 4];
    recv.read_exact(&mut len).await.map_err(|e| Error::Protocol(format!("file header: {e}")))?;
    let len = u32::from_be_bytes(len) as usize;
    if len > MAX_HEADER {
        return Err(Error::Protocol("file header too large".into()));
    }
    let mut buf = vec![0u8; len];
    recv.read_exact(&mut buf).await.map_err(|e| Error::Protocol(format!("file header: {e}")))?;
    match transport::decode(&buf)?.payload {
        Some(Payload::FileChunk(c)) => Ok(c),
        _ => Err(Error::Protocol("file stream without FileChunk header".into())),
    }
}

async fn receive_stream(inner: &Arc<Inner>, peer: &str, mut recv: RecvStream) -> Result<()> {
    let header = read_header(&mut recv).await?;
    let id = header.transfer_id.clone();
    let (gen, size, sha, offset) = {
        let inc = lock(&inner.files.inc);
        match inc.get(&id) {
            Some(t) if t.peer == peer && t.state == InState::Receiving && t.offset == header.offset => {
                (t.gen, t.offer.size, t.offer.sha256.clone(), t.offset)
            }
            _ => {
                drop(inc);
                let _ = recv.stop(2u32.into());
                return Err(Error::Protocol(format!("unexpected file stream for {id}")));
            }
        }
    };

    let partial = inner.files.partial_path(&id);
    tokio::fs::create_dir_all(partial.parent().expect("partial dir")).await?;
    let mut file = tokio::fs::OpenOptions::new().create(true).write(true).truncate(false).open(&partial).await?;
    file.set_len(offset).await?;
    file.seek(std::io::SeekFrom::Start(offset)).await?;

    let mut received = offset;
    let mut buf = vec![0u8; CHUNK];
    let mut last_report = Instant::now();
    loop {
        let n = match recv.read(&mut buf).await {
            Ok(Some(n)) => n,
            Ok(None) => break,
            Err(e) => {
                // Connection lost (or the sender restarted the stream): keep what we have.
                let _ = file.flush().await;
                let _ = file.sync_data().await;
                interrupted_in(inner, &id, gen, received);
                return Err(Error::Protocol(format!("stream interrupted at {received}: {e}")));
            }
        };
        if !in_current(inner, &id, gen) {
            let _ = recv.stop(3u32.into());
            let _ = file.flush().await;
            return Ok(()); // superseded (resume, cancel or decline)
        }
        if received + n as u64 > size {
            drop(file);
            fail_in(inner, &id, peer, "sender sent more bytes than offered").await;
            let _ = recv.stop(4u32.into());
            return Ok(());
        }
        file.write_all(&buf[..n]).await?;
        received += n as u64;
        if last_report.elapsed() >= PROGRESS_EVERY && received < size {
            last_report = Instant::now();
            inner.emit(NexusEvent::FileProgress {
                id: id.clone(),
                peer: peer.into(),
                direction: Direction::Incoming,
                bytes: received,
                total: size,
            });
            let _ = inner.send_raw(
                peer,
                Payload::FileAck(FileAck { progress: true, ..ack(&id, true, received) }),
            );
        }
    }
    file.flush().await?;
    file.sync_all().await?;
    drop(file);

    if received != size {
        interrupted_in(inner, &id, gen, received);
        return Err(Error::Protocol(format!("stream ended at {received} of {size}")));
    }
    inner.emit(NexusEvent::FileProgress {
        id: id.clone(),
        peer: peer.into(),
        direction: Direction::Incoming,
        bytes: size,
        total: size,
    });

    // Verify the whole file (including any bytes from before a resume).
    let digest = sha256_file_async(partial.clone()).await?;
    if digest.as_slice() != sha.as_slice() {
        fail_in(inner, &id, peer, "checksum mismatch").await;
        return Ok(());
    }
    let Some(t) = lock(&inner.files.inc).remove(&id) else { return Ok(()) };
    let dest = unique_path(&inner.files.download_dir, &t.offer.name);
    if let Err(e) = tokio::fs::rename(&partial, &dest).await {
        fail_in(inner, &id, peer, &format!("could not save file: {e}")).await;
        return Ok(());
    }
    let _ = inner.send_raw(peer, Payload::FileAck(FileAck { done: true, ..ack(&id, true, size) }));
    inner.emit(NexusEvent::FileCompleted {
        id,
        peer: peer.into(),
        direction: Direction::Incoming,
        path: Some(dest),
        resumed_from: t.resumed_from,
    });
    Ok(())
}

fn interrupted_in(inner: &Arc<Inner>, id: &str, gen: u64, bytes: u64) {
    let peer = {
        let mut inc = lock(&inner.files.inc);
        match inc.get_mut(id) {
            Some(t) if t.gen == gen && t.state == InState::Receiving => {
                t.state = InState::Interrupted;
                Some(t.peer.clone())
            }
            _ => None,
        }
    };
    if let Some(peer) = peer {
        inner.emit(NexusEvent::FileInterrupted { id: id.into(), peer, direction: Direction::Incoming, bytes });
    }
}

async fn fail_in(inner: &Arc<Inner>, id: &str, peer: &str, reason: &str) {
    lock(&inner.files.inc).remove(id);
    let _ = tokio::fs::remove_file(inner.files.partial_path(id)).await;
    let _ = inner.send_raw(peer, refuse(id, reason));
    inner.emit(NexusEvent::FileFailed {
        id: id.into(),
        peer: peer.into(),
        direction: Direction::Incoming,
        reason: reason.into(),
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_sanitized() {
        assert_eq!(sanitize_name("report.pdf"), "report.pdf");
        assert_eq!(sanitize_name("../../etc/passwd"), "passwd");
        assert_eq!(sanitize_name("C:\\Users\\x\\a:b?.txt"), "a_b_.txt");
        assert_eq!(sanitize_name(".."), "file");
        assert_eq!(sanitize_name(""), "file");
        assert_eq!(sanitize_name(".bashrc"), "bashrc");
        assert_eq!(sanitize_name("CON.txt"), "file-CON.txt");
        assert_eq!(sanitize_name("trailing. "), "trailing");
        assert_eq!(sanitize_name("photo\u{0}.jpg"), "photo_.jpg");
    }

    #[test]
    fn ids_are_validated() {
        assert!(valid_id(&new_transfer_id()));
        assert!(!valid_id(""));
        assert!(!valid_id("../x"));
        assert!(!valid_id(&"a".repeat(65)));
    }

    #[test]
    fn unique_paths_do_not_overwrite() {
        let dir = tempfile::tempdir().unwrap();
        let a = unique_path(dir.path(), "a.txt");
        assert_eq!(a, dir.path().join("a.txt"));
        std::fs::write(&a, b"1").unwrap();
        let b = unique_path(dir.path(), "a.txt");
        assert_eq!(b, dir.path().join("a (1).txt"));
        std::fs::write(&b, b"2").unwrap();
        assert_eq!(unique_path(dir.path(), "a.txt"), dir.path().join("a (2).txt"));
        std::fs::write(dir.path().join("noext"), b"").unwrap();
        assert_eq!(unique_path(dir.path(), "noext"), dir.path().join("noext (1)"));
    }

    #[test]
    fn file_hash_matches_in_memory_hash() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("x.bin");
        let data: Vec<u8> = (0..3_000_000u32).map(|i| (i * 7) as u8).collect();
        std::fs::write(&p, &data).unwrap();
        let want: [u8; 32] = Sha256::digest(&data).into();
        assert_eq!(sha256_file(&p).unwrap(), want);
    }

    #[test]
    fn mime_guess() {
        assert_eq!(guess_mime("a.PNG"), "image/png");
        assert_eq!(guess_mime("a.tar.zip"), "application/zip");
        assert_eq!(guess_mime("noext"), "application/octet-stream");
    }
}
