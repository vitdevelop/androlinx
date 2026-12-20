//! mDNS advertisement and browsing (`_androlinx._tcp`).

use anyhow::Result;
use mdns_sd::{ServiceDaemon, ServiceEvent, ServiceInfo};
use tokio::sync::mpsc;

use crate::{daemon::Ev, proto::MDNS_SERVICE};

/// Advertises this device and reports others to the hub. The returned daemon
/// must be kept alive.
pub fn start(id_hex: &str, name: &str, port: u16, hub: mpsc::Sender<Ev>) -> Result<ServiceDaemon> {
    let mdns = ServiceDaemon::new()?;
    let instance = &id_hex[..16];
    let host = format!("androlinx-{instance}.local.");
    let props = [("id", id_hex), ("name", name)];
    let info = ServiceInfo::new(MDNS_SERVICE, instance, &host, "", port, &props[..])?.enable_addr_auto();
    mdns.register(info)?;

    let rx = mdns.browse(MDNS_SERVICE)?;
    let me = id_hex.to_string();
    std::thread::Builder::new().name("mdns".into()).spawn(move || {
        while let Ok(ev) = rx.recv() {
            let ServiceEvent::ServiceResolved(svc) = ev else { continue };
            let Some(id) = svc.get_property_val_str("id") else { continue };
            if id == me || id.len() != 64 {
                continue;
            }
            let Some(ip) = svc.get_addresses_v4().into_iter().next() else { continue };
            let ev = Ev::Discovered {
                id: id.to_string(),
                name: svc.get_property_val_str("name").unwrap_or("?").to_string(),
                addr: format!("{ip}:{}", svc.get_port()),
            };
            if hub.blocking_send(ev).is_err() {
                break;
            }
        }
    })?;
    Ok(mdns)
}
