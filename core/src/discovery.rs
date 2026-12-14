//! mDNS/DNS-SD discovery on `_nexus._udp.local.`.
//!
//! Each node registers one instance named by its device id, with TXT records
//! `id`, `name`, `kind`, `pv` (protocol version). Browsing is push-based: mdns-sd delivers
//! resolve/remove events on a channel that we forward as [`DiscoveredEvent`]s.

use std::net::SocketAddr;

use mdns_sd::{ServiceDaemon, ServiceEvent, ServiceInfo};
use tokio::sync::mpsc;
use tracing::{debug, warn};

use crate::error::Result;
use crate::events::DiscoveredPeer;
use crate::proto::{DeviceInfo, DeviceKind};

pub const SERVICE_TYPE: &str = "_nexus._udp.local.";

#[derive(Debug, Clone)]
pub enum DiscoveredEvent {
    Found(DiscoveredPeer),
    Lost(String),
}

pub struct Discovery {
    daemon: ServiceDaemon,
    fullname: String,
}

impl Discovery {
    /// Announce `me` on `port` and start browsing. Peers (excluding ourselves) are sent on the
    /// returned channel until the `Discovery` is dropped.
    pub fn start(me: &DeviceInfo, port: u16) -> Result<(Self, mpsc::UnboundedReceiver<DiscoveredEvent>)> {
        let daemon = ServiceDaemon::new()?;
        let host = format!("nexus-{}.local.", &me.id[..8.min(me.id.len())]);
        let kind = me.kind.to_string();
        let props = [
            ("id", me.id.as_str()),
            ("name", me.name.as_str()),
            ("kind", kind.as_str()),
            ("pv", "1"),
        ];
        let info = ServiceInfo::new(SERVICE_TYPE, &me.id, &host, "", port, &props[..])?.enable_addr_auto();
        let fullname = info.get_fullname().to_string();
        daemon.register(info)?;

        let browse = daemon.browse(SERVICE_TYPE)?;
        let (tx, rx) = mpsc::unbounded_channel();
        let my_id = me.id.clone();
        tokio::spawn(async move {
            while let Ok(ev) = browse.recv_async().await {
                let out = match ev {
                    ServiceEvent::ServiceResolved(info) => match parse(&info) {
                        Some(p) if p.id != my_id => DiscoveredEvent::Found(p),
                        _ => continue,
                    },
                    ServiceEvent::ServiceRemoved(_, fullname) => {
                        let id = instance_of(&fullname);
                        if id == my_id {
                            continue;
                        }
                        DiscoveredEvent::Lost(id)
                    }
                    other => {
                        debug!(?other, "mdns event");
                        continue;
                    }
                };
                if tx.send(out).is_err() {
                    break;
                }
            }
        });
        Ok((Self { daemon, fullname }, rx))
    }
}

impl Drop for Discovery {
    fn drop(&mut self) {
        if let Err(e) = self.daemon.unregister(&self.fullname) {
            warn!("mdns unregister: {e}");
        }
        let _ = self.daemon.shutdown();
    }
}

fn instance_of(fullname: &str) -> String {
    fullname.split('.').next().unwrap_or_default().to_string()
}

fn parse(info: &ServiceInfo) -> Option<DiscoveredPeer> {
    let id = info
        .get_property_val_str("id")
        .map(str::to_owned)
        .unwrap_or_else(|| instance_of(info.get_fullname()));
    let port = info.get_port();
    let mut addrs: Vec<SocketAddr> = info.get_addresses().iter().map(|ip| SocketAddr::new(*ip, port)).collect();
    if addrs.is_empty() {
        return None;
    }
    // Prefer IPv4 first: link-local v6 needs a scope id that not every stack carries.
    addrs.sort_by_key(|a| !a.is_ipv4());
    Some(DiscoveredPeer {
        id,
        name: info.get_property_val_str("name").unwrap_or("unknown").to_owned(),
        kind: info
            .get_property_val_str("kind")
            .and_then(|k| k.parse::<i32>().ok())
            .and_then(|k| DeviceKind::try_from(k).ok())
            .unwrap_or(DeviceKind::Unspecified),
        addrs,
    })
}
