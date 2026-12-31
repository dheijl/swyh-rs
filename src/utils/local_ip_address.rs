//! Local network interface discovery.
//!
//! [`get_local_addr`] returns the preferred outbound IP address;
//! [`get_interfaces`] enumerates all IPv4 interfaces.

use crate::utils::ui_logger::{LogCategory, ui_log};
use if_addrs::IfAddr;
#[cfg(feature = "cli")]
use local_ip_address::local_ip;
use std::net::IpAddr;
#[cfg(not(feature = "cli"))]
use std::net::UdpSocket;

/// `get_local_address` - get the local ip address, return an `Option<String>`. when it fails, return `None`.
#[cfg(not(feature = "cli"))]
pub fn get_local_addr() -> Option<IpAddr> {
    // bind to IN_ADDR_ANY, can be multiple interfaces/addresses
    // try to connect to Google DNS so that we bind to an interface connected to the internet
    let Ok(socket) = UdpSocket::bind("0.0.0.0:0") else {
        return None;
    };
    socket.connect("8.8.8.8:80").ok()?;
    // now we can return the IP address of this interface
    Some(socket.local_addr().ok()?.ip())
}

#[cfg(feature = "cli")]
pub fn get_local_addr() -> Option<IpAddr> {
    local_ip().ok()
}

/// Returns the addresses of all IPv4 interfaces; empty (and logged) if they can't be enumerated.
pub fn get_interfaces() -> Vec<String> {
    let ifaces = if_addrs::get_if_addrs().unwrap_or_else(|e| {
        ui_log(
            LogCategory::Error,
            &format!("Unable to enumerate the network interfaces: {e}"),
        );
        Vec::new()
    });
    ifaces
        .iter()
        .filter(|iface| matches!(iface.addr, IfAddr::V4(..)))
        .map(|iface| iface.addr.ip().to_string())
        .collect()
}
