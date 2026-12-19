// License-Identifier: HGL
// Copyright (C) The uzcode Authors (see AUTHORS)

//! The addresses a host answers on besides its own: the Floating IPs of
//! its group (ADR-0002, #100), and the settings file that lists them.
//!
//! A Floating IP (Hetzner's Floating IP, UpCloud's floating IP) is routed
//! by the provider to whichever server holds it, but the server only
//! answers once the address is on its network interface. Every node of a
//! group gets its group's IPs in its join bundle and puts them on its
//! interface; the provider decides which node the traffic goes to, so
//! moving an IP to another node is one call to the provider, nothing on
//! the host.

use std::net::IpAddr;

use serde::{Deserialize, Serialize};

use crate::error::{Context, Result};

/// Where the addresses live on a host.
pub const SETTINGS_PATH: &str = "/etc/uz/address.toml";

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Settings {
    /// The Floating IPs to answer on: an IPv4 address, or an IPv6 one
    /// (the provider routes a /64 to the server; this is the address in
    /// it the host takes).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub floating_ips: Vec<String>,
}

impl Settings {
    /// The settings at `path`; none when there is no file.
    pub fn load(path: &str) -> Result<Settings> {
        let body = match std::fs::read_to_string(path) {
            Ok(body) => body,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Settings::default()),
            Err(e) => bail!("read {path}: {e}"),
        };
        let settings: Settings = toml::from_str(&body).with_ctx(|| format!("parse {path}"))?;
        settings.validate()?;
        Ok(settings)
    }

    pub fn encode(&self) -> Result<String> {
        self.validate()?;
        let body = toml::to_string(self).ctx("encode the addresses")?;
        Ok(format!(
            "# Written by the join bundle of the host's group; the uzcode daemon\n\
             # puts these addresses on the host's interface.\n\n{body}"
        ))
    }

    pub fn validate(&self) -> Result<()> {
        for ip in &self.floating_ips {
            if ip.parse::<IpAddr>().is_err() {
                bail!("floating IP {ip:?} is not an address");
            }
        }
        Ok(())
    }

    /// Each IP as `ip addr add` takes it: an IPv4 address alone (/32), an
    /// IPv6 one in its /64.
    pub fn prefixed(&self) -> Vec<String> {
        self.floating_ips
            .iter()
            .filter_map(|ip| ip.parse::<IpAddr>().ok())
            .map(|ip| match ip {
                IpAddr::V4(v4) => format!("{v4}/32"),
                IpAddr::V6(v6) => format!("{v6}/64"),
            })
            .collect()
    }
}

/// Put delivered addresses in place ([`SETTINGS_PATH`]); reports whether
/// anything changed.
pub fn accept(settings: &Settings) -> Result<bool> {
    crate::daemon::host::put(SETTINGS_PATH, settings.encode()?.as_bytes(), 0o644)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn floating_ips_go_on_as_a_host_or_a_64() {
        let s = Settings {
            floating_ips: vec!["203.0.113.7".into(), "2001:db8:1::1".into()],
        };
        assert_eq!(s.prefixed(), ["203.0.113.7/32", "2001:db8:1::1/64"]);
        let round: Settings = toml::from_str(&s.encode().unwrap()).unwrap();
        assert_eq!(round, s);
        let bad = Settings {
            floating_ips: vec!["nope".into()],
        };
        assert!(bad.encode().is_err());
    }
}
