//! End-to-end over real QUIC on loopback: connect, pair with a code, ping, sync clipboard,
//! reconnect with the pinned certificate, and reject a wrong code.

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use nexus_core::clipboard::{ClipboardProvider, MemoryClipboard};
use nexus_core::proto::{Notification};
use nexus_core::{DeviceKind, Envelope, NexusEvent, Node, NodeConfig, Payload};
use tokio::sync::broadcast::Receiver;

async fn node(name: &str, kind: DeviceKind, dir: &std::path::Path, clip: Arc<MemoryClipboard>) -> Node {
    let mut cfg = NodeConfig::new(name, kind, dir.join(name));
    cfg.listen = SocketAddr::from(([127, 0, 0, 1], 0));
    cfg.discovery = false;
    cfg.clipboard = Some(clip);
    Node::start(cfg).await.unwrap()
}

async fn wait_for<F: Fn(&NexusEvent) -> bool>(rx: &mut Receiver<NexusEvent>, f: F) -> NexusEvent {
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let ev = rx.recv().await.unwrap();
            if f(&ev) {
                return ev;
            }
        }
    })
    .await
    .expect("event did not arrive in time")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn pair_ping_and_sync_clipboard() {
    let dir = tempfile::tempdir().unwrap();
    let clip_mac = Arc::new(MemoryClipboard::default());
    let clip_win = Arc::new(MemoryClipboard::default());
    let mac = node("mac", DeviceKind::Mac, dir.path(), clip_mac.clone()).await;
    let win = node("win", DeviceKind::Windows, dir.path(), clip_win.clone()).await;
    let mut win_events = win.events();
    let mut mac_events = mac.events();

    // Unpaired: connect works, but app messages are refused.
    let win_id = mac.connect(win.local_addr().unwrap()).await.unwrap();
    assert_eq!(win_id, win.id());
    assert!(mac.send(&win_id, Envelope::default()).await.is_err());

    // Pairing with the code the Windows laptop shows.
    let code = win.arm_pairing();
    let dev = mac.pair_with(&win_id, &code).await.unwrap();
    assert_eq!(dev.name, "win");
    assert_eq!(dev.kind, DeviceKind::Windows);
    wait_for(&mut win_events, |e| matches!(e, NexusEvent::Paired(_))).await;
    assert_eq!(win.paired_devices().unwrap()[0].id, mac.id());
    assert_eq!(hex::encode(mac.paired_devices().unwrap()[0].fingerprint), win.fingerprint());

    // RTT.
    let rtt = mac.ping(&win_id).await.unwrap();
    assert!(rtt < Duration::from_secs(1));

    // Clipboard mac -> win, and no echo back.
    assert_eq!(mac.clipboard_changed("hello from mac"), 1);
    wait_for(&mut win_events, |e| matches!(e, NexusEvent::ClipboardChanged { .. })).await;
    assert_eq!(clip_win.get_text().unwrap().as_deref(), Some("hello from mac"));
    // Windows' OS watcher would now report the same text: must not bounce back.
    assert_eq!(win.clipboard_changed("hello from mac"), 0);

    // Clipboard win -> mac.
    assert_eq!(win.clipboard_changed("hello from windows"), 1);
    wait_for(&mut mac_events, |e| matches!(e, NexusEvent::ClipboardChanged { .. })).await;
    assert_eq!(clip_mac.get_text().unwrap().as_deref(), Some("hello from windows"));

    // Notifications flow once paired.
    let n = Notification { id: "1".into(), app: "WhatsApp".into(), title: "Mom".into(), body: "Dinner?".into(), ..Default::default() };
    win.send(mac.id(), Envelope { payload: Some(Payload::Notification(n)), ..Default::default() }).await.unwrap();
    let ev = wait_for(&mut mac_events, |e| matches!(e, NexusEvent::Notification { .. })).await;
    if let NexusEvent::Notification { notification, .. } = ev {
        assert_eq!(notification.title, "Mom");
    }

    // Restart the Windows node: same identity from its store, mac reconnects with the pin.
    let win_addr = win.local_addr().unwrap();
    win.shutdown();
    wait_for(&mut mac_events, |e| matches!(e, NexusEvent::Disconnected { .. })).await;
    drop(win);
    let mut cfg = NodeConfig::new("win", DeviceKind::Windows, dir.path().join("win"));
    cfg.listen = SocketAddr::from(([127, 0, 0, 1], 0));
    cfg.discovery = false;
    let win2 = Node::start(cfg).await.unwrap();
    assert_eq!(win2.id(), win_id, "identity persisted");
    assert_ne!(win2.local_addr().unwrap(), win_addr);
    mac.connect(win2.local_addr().unwrap()).await.unwrap();
    let rtt = mac.ping(&win_id).await.unwrap();
    assert!(rtt < Duration::from_secs(1));
    assert!(mac.connected().iter().any(|(d, paired)| d.id == win_id && *paired));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn wrong_code_is_rejected() {
    let dir = tempfile::tempdir().unwrap();
    let phone = node("phone", DeviceKind::Phone, dir.path(), Default::default()).await;
    let tv = node("tv", DeviceKind::Tv, dir.path(), Default::default()).await;
    let tv_id = phone.connect(tv.local_addr().unwrap()).await.unwrap();

    // No code armed yet.
    assert!(phone.pair_with(&tv_id, "123456").await.is_err());

    let code = tv.arm_pairing();
    let wrong = if code == "000000" { "000001" } else { "000000" };
    assert!(phone.pair_with(&tv_id, wrong).await.is_err());
    assert!(phone.paired_devices().unwrap().is_empty());
    assert!(tv.paired_devices().unwrap().is_empty());

    // The real code still works (attempt budget not exhausted).
    phone.pair_with(&tv_id, &code).await.unwrap();
    assert_eq!(phone.paired_devices().unwrap().len(), 1);
}
