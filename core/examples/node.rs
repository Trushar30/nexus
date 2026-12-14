//! Nexus CLI demo node.
//!
//! Run two of these (two terminals on one machine, or one per laptop on the same Wi-Fi):
//!
//! ```text
//! cargo run --example node -- --name mac --kind mac
//! cargo run --example node -- --name win --kind windows
//! ```
//!
//! Each prints a 6-digit pairing code. In one terminal: `/peers`, then `/pair 1 <code>`.
//! After that, any line you type that does not start with `/` is synced as clipboard text.

use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;

use anyhow::{anyhow, bail, Context, Result};
use nexus_core::clipboard::{ClipboardProvider, MemoryClipboard};
use nexus_core::proto::{Notification, NotificationActionDef};
use nexus_core::{DeviceKind, NexusEvent, Node, NodeConfig};
use tokio::io::{AsyncBufReadExt, BufReader};

const HELP: &str = "\
commands:
  /peers                     list discovered, connected and paired devices
  /connect <ip:port>         dial a peer directly (no mDNS, e.g. a Tailscale IP)
  /pair <#|name|id> <code>   pair with a peer using the code it shows
  /code                      show a fresh pairing code on this device
  /ping [#|name|id]          measure RTT (all connected peers if omitted)
  /notify <text>             send a test notification to paired peers (never TVs)
  /reply <id> <text>         reply to a notification a peer mirrored here
  /send <#|name|id> <path>   send a file (saved in the peer's Downloads/Nexus)
  /accept <transfer>         accept an offered file (prefix of its id)
  /decline <transfer>        decline an offered file
  /cancel <transfer>         cancel a transfer in either direction
  /dnd on|off                Do Not Disturb (mirrored to peers that sync DND)
  /quit
  anything else              synced to paired peers as clipboard text";

struct Args {
    name: String,
    kind: DeviceKind,
    data: PathBuf,
    port: u16,
    mdns: bool,
    system_clipboard: bool,
}

fn parse_args() -> Result<Args> {
    let mut a = Args {
        name: hostname(),
        kind: default_kind(),
        data: PathBuf::new(),
        port: 0,
        mdns: true,
        system_clipboard: false,
    };
    let mut it = std::env::args().skip(1);
    while let Some(flag) = it.next() {
        let mut val = || it.next().ok_or_else(|| anyhow!("{flag} needs a value"));
        match flag.as_str() {
            "--name" => a.name = val()?,
            "--kind" => {
                a.kind = match val()?.to_lowercase().as_str() {
                    "mac" => DeviceKind::Mac,
                    "windows" | "win" => DeviceKind::Windows,
                    "phone" => DeviceKind::Phone,
                    "tv" => DeviceKind::Tv,
                    k => bail!("unknown kind {k}"),
                }
            }
            "--data" => a.data = PathBuf::from(val()?),
            "--port" => a.port = val()?.parse().context("--port")?,
            "--no-mdns" => a.mdns = false,
            "--system-clipboard" => a.system_clipboard = true,
            "-h" | "--help" => {
                println!("usage: node [--name N] [--kind mac|windows|phone|tv] [--data DIR] [--port P] [--no-mdns] [--system-clipboard]\n\n{HELP}");
                std::process::exit(0);
            }
            other => bail!("unknown argument {other}"),
        }
    }
    if a.data.as_os_str().is_empty() {
        // Separate store per name so two nodes on one machine get distinct identities.
        a.data = std::env::temp_dir().join("nexus-demo").join(&a.name);
    }
    Ok(a)
}

fn hostname() -> String {
    std::env::var("COMPUTERNAME").or_else(|_| std::env::var("HOSTNAME")).unwrap_or_else(|_| "nexus-node".into())
}

fn default_kind() -> DeviceKind {
    if cfg!(target_os = "macos") {
        DeviceKind::Mac
    } else if cfg!(target_os = "windows") {
        DeviceKind::Windows
    } else {
        DeviceKind::Unspecified
    }
}

fn clipboard(system: bool) -> Result<Arc<dyn ClipboardProvider>> {
    if system {
        #[cfg(feature = "arboard")]
        return Ok(Arc::new(nexus_core::clipboard::SystemClipboard::new()?));
        #[cfg(not(feature = "arboard"))]
        bail!("--system-clipboard needs `--features arboard`");
    }
    Ok(Arc::new(MemoryClipboard::default()))
}

/// Stable numbering of every device this node knows about.
fn known(node: &Node) -> BTreeMap<String, String> {
    let mut m = BTreeMap::new();
    for d in node.discovered() {
        m.insert(d.id.clone(), format!("{} ({:?}) discovered at {:?}", d.name, d.kind, d.addrs));
    }
    for (d, paired) in node.connected() {
        let kind = DeviceKind::try_from(d.kind).unwrap_or(DeviceKind::Unspecified);
        m.insert(d.id.clone(), format!("{} ({kind:?}) connected{}", d.name, if paired { ", paired" } else { "" }));
    }
    for p in node.paired_devices().unwrap_or_default() {
        m.entry(p.id.clone()).or_insert_with(|| format!("{} ({:?}) paired, offline", p.name, p.kind));
    }
    m
}

fn resolve(node: &Node, sel: &str) -> Result<String> {
    let k = known(node);
    if let Ok(i) = sel.parse::<usize>() {
        if let Some(id) = k.keys().nth(i.wrapping_sub(1)) {
            return Ok(id.clone());
        }
    }
    let names: BTreeMap<String, String> = node
        .discovered()
        .into_iter()
        .map(|d| (d.id, d.name))
        .chain(node.connected().into_iter().map(|(d, _)| (d.id, d.name)))
        .chain(node.paired_devices().unwrap_or_default().into_iter().map(|p| (p.id, p.name)))
        .collect();
    let hits: Vec<_> = k
        .keys()
        .filter(|id| id.starts_with(sel) || names.get(*id).is_some_and(|n| n.eq_ignore_ascii_case(sel)))
        .collect();
    match hits.as_slice() {
        [one] => Ok((*one).clone()),
        [] => bail!("no peer matches {sel:?} (see /peers)"),
        _ => bail!("{sel:?} is ambiguous"),
    }
}

async fn run_command(node: &Node, line: &str) -> Result<bool> {
    let mut parts = line.split_whitespace();
    let cmd = parts.next().unwrap_or_default();
    let rest: Vec<&str> = parts.collect();
    match cmd {
        "/quit" | "/exit" => return Ok(false),
        "/help" => println!("{HELP}"),
        "/peers" => {
            let k = known(node);
            if k.is_empty() {
                println!("no peers yet (waiting for mDNS; or /connect <ip:port>)");
            }
            for (i, (id, desc)) in k.iter().enumerate() {
                println!("  {}. {}  {}", i + 1, &id[..12], desc);
            }
        }
        "/connect" => {
            let addr: SocketAddr = rest.first().ok_or_else(|| anyhow!("usage: /connect ip:port"))?.parse()?;
            let id = node.connect(addr).await?;
            println!("connected to {}", &id[..12]);
        }
        "/pair" => {
            let [sel, code] = rest.as_slice() else { bail!("usage: /pair <#|id> <code>") };
            let id = resolve(node, sel)?;
            let dev = node.pair_with(&id, code).await?;
            println!("  pinned certificate {}…", hex::encode(&dev.fingerprint[..8]));
        }
        "/code" => println!("pairing code: {}", node.arm_pairing()),
        "/ping" => {
            let targets = match rest.first() {
                Some(sel) => vec![resolve(node, sel)?],
                None => node.connected().into_iter().map(|(d, _)| d.id).collect(),
            };
            if targets.is_empty() {
                println!("nobody connected");
            }
            for id in targets {
                match node.ping(&id).await {
                    Ok(rtt) => println!("  {}: rtt {:.2} ms", &id[..12], rtt.as_secs_f64() * 1000.0),
                    Err(e) => println!("  {}: {e}", &id[..12]),
                }
            }
        }
        "/notify" => {
            let n = Notification {
                id: format!("demo-{}", rand_id()),
                app: "Nexus demo".into(),
                title: node.info().name.clone(),
                body: rest.join(" "),
                actions: vec![NotificationActionDef { id: "reply".into(), label: "Reply".into(), accepts_text: true }],
                ..Default::default()
            };
            println!("  sent to {} device(s)", node.notify(n));
        }
        "/reply" => {
            let [id, words @ ..] = rest.as_slice() else { bail!("usage: /reply <notification id> <text>") };
            let from = NOTES
                .lock()
                .unwrap()
                .get(*id)
                .cloned()
                .ok_or_else(|| anyhow!("unknown notification {id}"))?;
            node.reply_to_notification(&from, id, &words.join(" ")).await?;
            println!("  replied");
        }
        "/send" => {
            let [sel, path @ ..] = rest.as_slice() else { bail!("usage: /send <#|id> <path>") };
            let id = resolve(node, sel)?;
            let t = node.send_file(&id, path.join(" ")).await?;
            TRANSFERS.lock().unwrap().push(t.id.clone());
            println!("  offered {} ({} bytes) as {}", t.name, t.size, &t.id[..8]);
        }
        "/accept" | "/decline" | "/cancel" => {
            let prefix = rest.first().ok_or_else(|| anyhow!("usage: {cmd} <transfer id prefix>"))?;
            let id = TRANSFERS
                .lock()
                .unwrap()
                .iter()
                .find(|t| t.starts_with(prefix))
                .cloned()
                .ok_or_else(|| anyhow!("no transfer {prefix}"))?;
            match cmd {
                "/accept" => node.accept_file(&id)?,
                "/decline" => node.decline_file(&id)?,
                _ => node.cancel_transfer(&id)?,
            }
        }
        "/dnd" => {
            node.set_dnd(matches!(rest.first(), Some(&"on")));
            println!("  dnd {}", if node.dnd() { "on" } else { "off" });
        }
        _ => println!("unknown command, try /help"),
    }
    Ok(true)
}

fn rand_id() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

/// notification id -> device that mirrored it; transfer ids seen (for /reply, /accept).
static NOTES: std::sync::LazyLock<std::sync::Mutex<std::collections::HashMap<String, String>>> =
    std::sync::LazyLock::new(Default::default);
static TRANSFERS: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

fn print_event(ev: &NexusEvent) {
    match ev {
        NexusEvent::PeerDiscovered(p) => println!("◉ discovered {} ({:?}) {:?}", p.name, p.kind, p.addrs),
        NexusEvent::PeerLost { id } => println!("○ lost {}", &id[..12]),
        NexusEvent::Connected { device, paired, addr } => {
            println!("⇄ connected {} at {addr}{}", device.name, if *paired { " (paired)" } else { " (not paired)" })
        }
        NexusEvent::Disconnected { id } => println!("✕ disconnected {}", &id[..12]),
        NexusEvent::PairingRequested { device } => println!("… {} is pairing with us", device.name),
        NexusEvent::Paired(d) => println!("✓ paired with {}", d.name),
        NexusEvent::PairingFailed { reason, .. } => println!("✗ pairing failed: {reason}"),
        NexusEvent::ClipboardChanged { update, .. } if update.mime == "image/png" => {
            println!("📋 clipboard ← image ({} bytes, seq {})", update.data.len(), update.seq)
        }
        NexusEvent::ClipboardChanged { update, .. } => println!("📋 clipboard ← {:?} (seq {})", update.text, update.seq),
        NexusEvent::Notification { from, notification: n } => {
            NOTES.lock().unwrap().insert(n.id.clone(), from.clone());
            println!("🔔 {}: {} — {}   (/reply {} …)", n.app, n.title, n.body, n.id)
        }
        NexusEvent::NotificationAction { action, .. } => {
            println!("↩ reply to {}: {:?}", action.notification_id, action.reply_text)
        }
        NexusEvent::PeerStatus { from, status } => println!("· {} dnd={}", &from[..12], status.dnd),
        NexusEvent::DndChanged { on, from } => {
            println!("☾ dnd {} {}", if *on { "on" } else { "off" }, from.as_deref().map(|f| format!("(from {})", &f[..12])).unwrap_or_default())
        }
        NexusEvent::FileOffered(t) => {
            TRANSFERS.lock().unwrap().push(t.id.clone());
            println!("📦 {} offers {} ({} bytes): /accept {} or /decline {}", &t.peer[..12], t.name, t.size, &t.id[..8], &t.id[..8])
        }
        NexusEvent::FileProgress { id, bytes, total, direction, .. } => {
            println!("  {} {} {:>3}%", direction.as_str(), &id[..8], bytes * 100 / (*total).max(1))
        }
        NexusEvent::FileInterrupted { id, bytes, .. } => println!("⏸ {} interrupted at {bytes} bytes (resumes on reconnect)", &id[..8]),
        NexusEvent::FileCompleted { id, path, resumed_from, .. } => println!(
            "✓ {} done, sha-256 verified{}{}",
            &id[..8],
            path.as_ref().map(|p| format!(", saved to {}", p.display())).unwrap_or_default(),
            if *resumed_from > 0 { format!(" (resumed at {resumed_from})") } else { String::new() }
        ),
        NexusEvent::FileFailed { id, reason, .. } => println!("✗ {} failed: {reason}", &id[..8]),
        NexusEvent::Message { from, envelope } => println!("✉ {} sent {:?}", &from[..12], envelope.payload),
        NexusEvent::Error { message } => println!("! {message}"),
        NexusEvent::Started { .. } | NexusEvent::PairingCodeArmed { .. } | NexusEvent::Pong { .. } => {}
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "nexus_core=info".into()))
        .init();
    let args = parse_args()?;

    let mut cfg = NodeConfig::new(&args.name, args.kind, &args.data);
    cfg.listen = SocketAddr::from(([0, 0, 0, 0], args.port));
    cfg.discovery = args.mdns;
    cfg.clipboard = Some(clipboard(args.system_clipboard)?);
    let node = Node::start(cfg).await?;

    let mut events = node.events();
    tokio::spawn(async move {
        while let Ok(ev) = events.recv().await {
            print_event(&ev);
        }
    });

    println!("Nexus node {:?} ({:?})", args.name, args.kind);
    println!("  id          {}", node.id());
    println!("  listening   {}", node.local_addr()?);
    println!("  data        {}", args.data.display());
    println!("  paired      {}", node.paired_devices()?.len());
    println!("  pairing code: {}   (valid 5 min, 3 attempts)", node.arm_pairing());
    println!("{HELP}\n");

    let mut lines = BufReader::new(tokio::io::stdin()).lines();
    while let Some(line) = lines.next_line().await? {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        if line.starts_with('/') {
            match run_command(&node, line).await {
                Ok(true) => {}
                Ok(false) => break,
                Err(e) => println!("error: {e}"),
            }
        } else {
            let n = node.clipboard_changed(line);
            println!("📋 clipboard → {n} peer(s)");
        }
    }
    node.shutdown();
    Ok(())
}
