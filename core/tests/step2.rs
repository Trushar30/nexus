//! Step 2 end-to-end over real QUIC on loopback: file transfer (accept, decline, verify,
//! resume after a dropped connection), image clipboard, notifications with reply, DND sync
//! and the never-to-TV rule.

use std::net::SocketAddr;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use nexus_core::clipboard::{ClipContent, ClipboardProvider, MemoryClipboard};
use nexus_core::proto::Notification;
use nexus_core::{DeviceKind, Direction, Envelope, NexusEvent, Node, NodeConfig, Payload};
use tokio::sync::broadcast::Receiver;

struct Dev {
    node: Node,
    clip: Arc<MemoryClipboard>,
}

async fn dev(name: &str, kind: DeviceKind, dir: &Path, chunk_delay: Option<Duration>) -> Dev {
    let clip = Arc::new(MemoryClipboard::default());
    let mut cfg = NodeConfig::new(name, kind, dir.join(name));
    cfg.listen = SocketAddr::from(([127, 0, 0, 1], 0));
    cfg.discovery = false;
    cfg.clipboard = Some(clip.clone());
    cfg.download_dir = dir.join(name).join("Downloads").join("Nexus");
    cfg.file_chunk_delay = chunk_delay;
    Dev { node: Node::start(cfg).await.unwrap(), clip }
}

async fn wait_for<F: FnMut(&NexusEvent) -> bool>(rx: &mut Receiver<NexusEvent>, secs: u64, mut f: F) -> NexusEvent {
    tokio::time::timeout(Duration::from_secs(secs), async {
        loop {
            match rx.recv().await {
                Ok(ev) if f(&ev) => return ev,
                Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                Err(e) => panic!("event bus closed: {e}"),
            }
        }
    })
    .await
    .expect("event did not arrive in time")
}

/// Connect `a` to `b` and pair them.
async fn pair(a: &Node, b: &Node) {
    let mut b_events = b.events();
    let id = a.connect(b.local_addr().unwrap()).await.unwrap();
    let code = b.arm_pairing();
    a.pair_with(&id, &code).await.unwrap();
    wait_for(&mut b_events, 10, |e| matches!(e, NexusEvent::Paired(_))).await;
}

fn test_file(dir: &Path, name: &str, len: usize) -> (std::path::PathBuf, Vec<u8>) {
    let data: Vec<u8> = (0..len).map(|i| ((i * 31) ^ (i >> 9)) as u8).collect();
    let p = dir.join(name);
    std::fs::write(&p, &data).unwrap();
    (p, data)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn file_transfer_accept_verify_and_decline() {
    let dir = tempfile::tempdir().unwrap();
    let mac = dev("mac", DeviceKind::Mac, dir.path(), None).await;
    let win = dev("win", DeviceKind::Windows, dir.path(), None).await;
    pair(&mac.node, &win.node).await;
    let mut mac_ev = mac.node.events();
    let mut win_ev = win.node.events();

    // 1. Accept: a 3 MB file (12 chunks) arrives intact in Downloads/Nexus.
    let (path, data) = test_file(dir.path(), "holiday photo.jpg", 3 * 1024 * 1024 + 123);
    let t = mac.node.send_file(win.node.id(), &path).await.unwrap();
    assert_eq!(t.size, data.len() as u64);
    assert_eq!(t.direction, Direction::Outgoing);
    assert_eq!(t.mime, "image/jpeg");
    let offered = wait_for(&mut win_ev, 10, |e| matches!(e, NexusEvent::FileOffered(_))).await;
    let NexusEvent::FileOffered(info) = offered else { unreachable!() };
    assert_eq!((info.id.as_str(), info.name.as_str(), info.direction), (t.id.as_str(), "holiday photo.jpg", Direction::Incoming));
    win.node.accept_file(&info.id).unwrap();

    let done = wait_for(&mut win_ev, 20, |e| {
        matches!(e, NexusEvent::FileCompleted { id, .. } if *id == t.id) || matches!(e, NexusEvent::FileFailed { .. })
    })
    .await;
    let NexusEvent::FileCompleted { path: Some(saved), resumed_from, direction, .. } = done else {
        panic!("transfer failed: {done:?}")
    };
    assert_eq!(direction, Direction::Incoming);
    assert_eq!(resumed_from, 0);
    assert_eq!(saved, win.node.download_dir().join("holiday photo.jpg"));
    assert_eq!(std::fs::read(&saved).unwrap(), data);
    // The sender learns it was verified, with a final 100% progress.
    let mut saw_full = false;
    wait_for(&mut mac_ev, 10, |e| {
        if let NexusEvent::FileProgress { id, bytes, total, .. } = e {
            saw_full |= *id == t.id && bytes == total;
        }
        matches!(e, NexusEvent::FileCompleted { id, direction: Direction::Outgoing, .. } if *id == t.id)
    })
    .await;
    assert!(saw_full);
    // No partial file left behind.
    let partial_dir = win.node.download_dir().join(".partial");
    assert_eq!(std::fs::read_dir(&partial_dir).map(|d| d.count()).unwrap_or(0), 0);

    // 2. Same name again: saved next to the first, never overwriting it.
    let t2 = mac.node.send_file(win.node.id(), &path).await.unwrap();
    wait_for(&mut win_ev, 10, |e| matches!(e, NexusEvent::FileOffered(i) if i.id == t2.id)).await;
    win.node.accept_file(&t2.id).unwrap();
    let done = wait_for(&mut win_ev, 20, |e| matches!(e, NexusEvent::FileCompleted { id, .. } if *id == t2.id)).await;
    let NexusEvent::FileCompleted { path: Some(saved2), .. } = done else { unreachable!() };
    assert_eq!(saved2, win.node.download_dir().join("holiday photo (1).jpg"));

    // 3. Decline: the sender gets FileFailed("declined") and nothing is written.
    let (small, _) = test_file(dir.path(), "notes.txt", 10);
    let t3 = mac.node.send_file(win.node.id(), &small).await.unwrap();
    wait_for(&mut win_ev, 10, |e| matches!(e, NexusEvent::FileOffered(i) if i.id == t3.id)).await;
    win.node.decline_file(&t3.id).unwrap();
    let failed = wait_for(&mut mac_ev, 10, |e| matches!(e, NexusEvent::FileFailed { id, .. } if *id == t3.id)).await;
    let NexusEvent::FileFailed { reason, direction, .. } = failed else { unreachable!() };
    assert_eq!((reason.as_str(), direction), ("declined", Direction::Outgoing));
    assert!(!win.node.download_dir().join("notes.txt").exists());

    // 4. Empty file works too.
    let (empty, _) = test_file(dir.path(), "empty.bin", 0);
    let t4 = mac.node.send_file(win.node.id(), &empty).await.unwrap();
    wait_for(&mut win_ev, 10, |e| matches!(e, NexusEvent::FileOffered(i) if i.id == t4.id)).await;
    win.node.accept_file(&t4.id).unwrap();
    let done = wait_for(&mut win_ev, 10, |e| matches!(e, NexusEvent::FileCompleted { id, .. } if *id == t4.id)).await;
    let NexusEvent::FileCompleted { path: Some(p), .. } = done else { unreachable!() };
    assert_eq!(std::fs::metadata(p).unwrap().len(), 0);

    mac.node.shutdown();
    win.node.shutdown();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn file_transfer_resumes_after_dropped_connection() {
    let dir = tempfile::tempdir().unwrap();
    // 64 KiB of slack per 10 ms on the sender so the transfer takes ~1.3 s and can be cut.
    let mac = dev("mac", DeviceKind::Mac, dir.path(), Some(Duration::from_millis(40))).await;
    let win = dev("win", DeviceKind::Windows, dir.path(), None).await;
    pair(&mac.node, &win.node).await;
    let mut mac_ev = mac.node.events();
    let mut win_ev = win.node.events();

    let (path, data) = test_file(dir.path(), "dataset.bin", 8 * 1024 * 1024 + 17); // 33 chunks
    let t = mac.node.send_file(win.node.id(), &path).await.unwrap();
    wait_for(&mut win_ev, 10, |e| matches!(e, NexusEvent::FileOffered(i) if i.id == t.id)).await;
    win.node.accept_file(&t.id).unwrap();

    // Wait until a real chunk of the file is on the receiver's disk...
    wait_for(&mut win_ev, 20, |e| {
        matches!(e, NexusEvent::FileProgress { id, bytes, .. } if *id == t.id && *bytes >= 2 * 1024 * 1024)
    })
    .await;
    // ... then drop the connection (Wi-Fi blip / laptop lid).
    assert!(mac.node.disconnect(win.node.id()));
    let ev = wait_for(&mut win_ev, 10, |e| matches!(e, NexusEvent::FileInterrupted { id, .. } if *id == t.id)).await;
    let NexusEvent::FileInterrupted { bytes: kept, .. } = ev else { unreachable!() };
    wait_for(&mut mac_ev, 10, |e| matches!(e, NexusEvent::FileInterrupted { id, .. } if *id == t.id)).await;
    assert!(kept >= 2 * 1024 * 1024 && kept < data.len() as u64, "kept {kept}");
    assert!(!win.node.download_dir().join("dataset.bin").exists());

    // Reconnect (pinned cert). The sender re-offers; the receiver resumes from its partial
    // file without asking the user again.
    mac.node.connect(win.node.local_addr().unwrap()).await.unwrap();
    let done = wait_for(&mut win_ev, 30, |e| {
        matches!(e, NexusEvent::FileCompleted { id, .. } if *id == t.id)
            || matches!(e, NexusEvent::FileFailed { .. })
            || matches!(e, NexusEvent::FileOffered(_))
    })
    .await;
    let NexusEvent::FileCompleted { path: Some(saved), resumed_from, .. } = done else {
        panic!("expected completion after resume, got {done:?}")
    };
    assert!(resumed_from >= kept.min(2 * 1024 * 1024), "resumed from {resumed_from}, kept {kept}");
    assert!(resumed_from < data.len() as u64);
    assert_eq!(std::fs::read(saved).unwrap(), data, "resumed file must be byte-identical");
    let done = wait_for(&mut mac_ev, 10, |e| {
        matches!(e, NexusEvent::FileCompleted { id, direction: Direction::Outgoing, .. } if *id == t.id)
    })
    .await;
    let NexusEvent::FileCompleted { resumed_from: sender_resumed, .. } = done else { unreachable!() };
    assert!(sender_resumed > 0);

    mac.node.shutdown();
    win.node.shutdown();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn corrupted_partial_file_fails_checksum_and_cancel_works() {
    let dir = tempfile::tempdir().unwrap();
    let mac = dev("mac", DeviceKind::Mac, dir.path(), Some(Duration::from_millis(30))).await;
    let win = dev("win", DeviceKind::Windows, dir.path(), None).await;
    pair(&mac.node, &win.node).await;
    let mut mac_ev = mac.node.events();
    let mut win_ev = win.node.events();

    // A partial file whose bytes do not match: resume from it, then the SHA-256 check fails.
    let (path, _) = test_file(dir.path(), "a.bin", 600_000);
    let t = mac.node.send_file(win.node.id(), &path).await.unwrap();
    wait_for(&mut win_ev, 10, |e| matches!(e, NexusEvent::FileOffered(i) if i.id == t.id)).await;
    let partial = win.node.download_dir().join(".partial").join(format!("{}.part", t.id));
    std::fs::create_dir_all(partial.parent().unwrap()).unwrap();
    std::fs::write(&partial, vec![0xEE; 100_000]).unwrap();
    win.node.accept_file(&t.id).unwrap();
    let ev = wait_for(&mut win_ev, 20, |e| matches!(e, NexusEvent::FileFailed { id, .. } | NexusEvent::FileCompleted { id, .. } if *id == t.id)).await;
    let NexusEvent::FileFailed { reason, .. } = ev else { panic!("corrupt resume must not complete: {ev:?}") };
    assert_eq!(reason, "checksum mismatch");
    wait_for(&mut mac_ev, 10, |e| matches!(e, NexusEvent::FileFailed { id, .. } if *id == t.id)).await;
    assert!(!partial.exists());
    assert!(!win.node.download_dir().join("a.bin").exists());

    // Receiver cancels mid-way: both sides report failure, partial data is removed.
    let (big, _) = test_file(dir.path(), "b.bin", 4 * 1024 * 1024);
    let t2 = mac.node.send_file(win.node.id(), &big).await.unwrap();
    wait_for(&mut win_ev, 10, |e| matches!(e, NexusEvent::FileOffered(i) if i.id == t2.id)).await;
    win.node.accept_file(&t2.id).unwrap();
    wait_for(&mut win_ev, 20, |e| matches!(e, NexusEvent::FileProgress { id, bytes, .. } if *id == t2.id && *bytes > 0)).await;
    win.node.cancel_transfer(&t2.id).unwrap();
    let ev = wait_for(&mut mac_ev, 10, |e| matches!(e, NexusEvent::FileFailed { id, .. } if *id == t2.id)).await;
    let NexusEvent::FileFailed { reason, .. } = ev else { unreachable!() };
    assert_eq!(reason, "cancelled by receiver");
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(!win.node.download_dir().join(".partial").join(format!("{}.part", t2.id)).exists());

    mac.node.shutdown();
    win.node.shutdown();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn image_clipboard_syncs_without_echo() {
    let dir = tempfile::tempdir().unwrap();
    let mac = dev("mac", DeviceKind::Mac, dir.path(), None).await;
    let win = dev("win", DeviceKind::Windows, dir.path(), None).await;
    pair(&mac.node, &win.node).await;
    let mut win_ev = win.node.events();

    let png = [b"\x89PNG\r\n\x1a\n".as_slice(), &[7u8; 2048]].concat();
    assert_eq!(mac.node.clipboard_changed_content(&ClipContent::Png(png.clone())), 1);
    wait_for(&mut win_ev, 10, |e| matches!(e, NexusEvent::ClipboardChanged { update, .. } if update.mime == "image/png")).await;
    assert_eq!(win.clip.get().unwrap(), Some(ClipContent::Png(png.clone())));
    // Windows' watcher reports the image it just received: not sent back.
    assert_eq!(win.node.clipboard_changed_content(&ClipContent::Png(png)), 0);
    // Over the size limit: not sent at all.
    let huge = ClipContent::Png(vec![0x89; nexus_core::clipboard::MAX_IMAGE_BYTES + 1]);
    assert_eq!(mac.node.clipboard_changed_content(&huge), 0);
    // Text still works after an image.
    assert_eq!(mac.node.clipboard_changed("after image"), 1);
    wait_for(&mut win_ev, 10, |e| matches!(e, NexusEvent::ClipboardChanged { update, .. } if update.text == "after image")).await;
    assert_eq!(win.clip.get_text().unwrap().as_deref(), Some("after image"));

    mac.node.shutdown();
    win.node.shutdown();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn notifications_reply_dnd_sync_and_never_to_tv() {
    let dir = tempfile::tempdir().unwrap();
    let phone = dev("phone", DeviceKind::Phone, dir.path(), None).await;
    let mac = dev("mac", DeviceKind::Mac, dir.path(), None).await;
    let tv = dev("tv", DeviceKind::Tv, dir.path(), None).await;
    pair(&phone.node, &mac.node).await;
    pair(&phone.node, &tv.node).await;
    let mut phone_ev = phone.node.events();
    let mut mac_ev = mac.node.events();
    let mut tv_ev = tv.node.events();

    // The phone mirrors a notification: the Mac gets it, the TV never does.
    let n = Notification {
        id: "wa-1".into(),
        app: "WhatsApp".into(),
        title: "Mom".into(),
        body: "Dinner at 9?".into(),
        ..Default::default()
    };
    assert_eq!(phone.node.notify(n.clone()), 1, "notify skips the TV");
    let ev = wait_for(&mut mac_ev, 10, |e| matches!(e, NexusEvent::Notification { .. })).await;
    let NexusEvent::Notification { from, notification } = ev else { unreachable!() };
    assert_eq!((from.as_str(), notification.body.as_str()), (phone.node.id(), "Dinner at 9?"));
    assert!(notification.posted_at_ms > 0);
    // Explicit send to the TV is refused too.
    let env = Envelope { payload: Some(Payload::Notification(n)), ..Default::default() };
    assert!(phone.node.send(tv.node.id(), env).await.is_err());

    // Quick reply from the Mac goes back to the phone.
    mac.node.reply_to_notification(phone.node.id(), "wa-1", "Yes, see you").await.unwrap();
    let ev = wait_for(&mut phone_ev, 10, |e| matches!(e, NexusEvent::NotificationAction { .. })).await;
    let NexusEvent::NotificationAction { from, action } = ev else { unreachable!() };
    assert_eq!(from, mac.node.id());
    assert_eq!((action.notification_id.as_str(), action.action_id.as_str(), action.reply_text.as_str()), ("wa-1", "reply", "Yes, see you"));

    // DND: turning it on at the Mac mirrors to the phone (both sync by default).
    assert!(!phone.node.dnd());
    mac.node.set_dnd(true);
    wait_for(&mut phone_ev, 10, |e| matches!(e, NexusEvent::DndChanged { on: true, from: Some(_) })).await;
    assert!(phone.node.dnd());
    assert!(mac.node.dnd());
    assert_eq!(phone.node.peer_status(mac.node.id()).map(|s| s.dnd), Some(true));
    // Off at the phone mirrors back (newer change wins, no ping-pong).
    phone.node.set_dnd(false);
    wait_for(&mut mac_ev, 10, |e| matches!(e, NexusEvent::DndChanged { on: false, from: Some(_) })).await;
    assert!(!mac.node.dnd());
    // A device that opted out of sync keeps its own state.
    mac.node.set_dnd_sync(false);
    tokio::time::sleep(Duration::from_millis(100)).await;
    phone.node.set_dnd(true);
    wait_for(&mut mac_ev, 10, |e| matches!(e, NexusEvent::PeerStatus { status, .. } if status.dnd)).await;
    assert!(!mac.node.dnd());

    // The TV saw no notification at all.
    tokio::time::sleep(Duration::from_millis(100)).await;
    while let Ok(ev) = tv_ev.try_recv() {
        assert!(!matches!(ev, NexusEvent::Notification { .. }), "TV received a notification");
    }

    phone.node.shutdown();
    mac.node.shutdown();
    tv.node.shutdown();
}
