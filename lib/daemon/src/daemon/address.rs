// License-Identifier: HGL
// Copyright (C) The uzcode Authors (see AUTHORS)

//! The group's Floating IPs on the host's interface, as a daemon module
//! (see [`crate::address`]).
//!
//! Every tick it makes sure each address of [`crate::address::SETTINGS_PATH`]
//! is on the interface the default route leaves by, so a reboot, or
//! networking restarted by hand, doesn't leave the host deaf to an IP the
//! provider sends it. An address taken out of the settings comes off
//! again. Stopping the daemon leaves them: the provider decides where the
//! traffic goes, and an upgrade of the daemon shouldn't drop the edge.

use std::process::{Command, Stdio};

use serde_json::Value;

use crate::address::{SETTINGS_PATH, Settings};
use crate::daemon::Module;
use crate::error::{Context, Result};

#[derive(Default)]
pub struct Address {
    /// What this module put on which interface, to take off what the
    /// settings no longer list.
    added: Vec<(String, String)>,
}

impl Module for Address {
    fn name(&self) -> &'static str {
        "address"
    }

    fn reconcile(&mut self, force: bool) -> Result<()> {
        let settings = Settings::load(SETTINGS_PATH)?;
        let wanted = settings.prefixed();
        for (dev, addr) in std::mem::take(&mut self.added) {
            if wanted.contains(&addr) {
                self.added.push((dev, addr));
            } else {
                ip(&["addr", "del", &addr, "dev", &dev])?;
                eprintln!("address: {addr} off {dev}");
            }
        }
        for addr in &wanted {
            let v6 = addr.contains(':');
            let dev = default_dev(v6)?;
            if !has(&dev, addr)? {
                ip(&["addr", "add", addr, "dev", &dev])?;
                eprintln!("address: {addr} on {dev}");
            } else if force {
                eprintln!("address: {addr} is on {dev}");
            }
            if !self.added.iter().any(|(d, a)| *d == dev && a == addr) {
                self.added.push((dev, addr.clone()));
            }
        }
        Ok(())
    }

    fn stop(&mut self) -> Result<()> {
        Ok(())
    }
}

/// `ip ARGS`, its output.
fn ip(args: &[&str]) -> Result<String> {
    let out = Command::new("ip")
        .args(args)
        .stdin(Stdio::null())
        .output()
        .ctx("run ip")?;
    if !out.status.success() {
        bail!(
            "ip {}: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// The interface the default route of the family leaves by.
fn default_dev(v6: bool) -> Result<String> {
    let family = if v6 { "-6" } else { "-4" };
    let out = ip(&[family, "-j", "route", "show", "default"])?;
    let routes: Value = serde_json::from_str(&out).ctx("parse ip route")?;
    first_dev(&routes).ok_or_else(|| err!("no default route ({family}) to put the address on"))
}

fn first_dev(routes: &Value) -> Option<String> {
    routes
        .as_array()?
        .iter()
        .find_map(|r| r["dev"].as_str())
        .map(str::to_string)
}

/// Whether `addr` (`ip/prefix`) is on `dev`.
fn has(dev: &str, addr: &str) -> Result<bool> {
    let out = ip(&["-j", "addr", "show", "dev", dev])?;
    let links: Value = serde_json::from_str(&out).ctx("parse ip addr")?;
    Ok(on(&links, addr))
}

fn on(links: &Value, addr: &str) -> bool {
    let (want, _) = addr.split_once('/').unwrap_or((addr, ""));
    links
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|l| l["addr_info"].as_array().into_iter().flatten())
        .any(|a| a["local"].as_str() == Some(want))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_route_and_the_addresses_are_read_from_ip_json() {
        let routes =
            serde_json::json!([{"dst": "default", "gateway": "172.31.1.1", "dev": "eth0"}]);
        assert_eq!(first_dev(&routes).as_deref(), Some("eth0"));
        assert_eq!(first_dev(&serde_json::json!([])), None);
        let links = serde_json::json!([{"ifname": "eth0", "addr_info": [
            {"family": "inet", "local": "203.0.113.7", "prefixlen": 32},
        ]}]);
        assert!(on(&links, "203.0.113.7/32"));
        assert!(!on(&links, "203.0.113.8/32"));
    }
}
