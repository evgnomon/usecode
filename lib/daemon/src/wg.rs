// License-Identifier: HGL
// Copyright (C) The Usecode Authors (see AUTHORS)

//! Manages the WireGuard interface using the ip(8) and wg(8)
//! command-line tools shipped by the wireguard-tools package.

use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::process::{Command, Stdio};

use tempfile::TempDir;

use crate::config::Config;
use crate::error::{Context, Result};
use crate::keys;

/// Bring up the WireGuard interface described by `cfg`: create the link
/// (if missing), assign the address, load the private key and peers, and
/// set the link up. It is idempotent; calling it on an already-up
/// interface reapplies the configuration.
pub fn up(cfg: &Config) -> Result<()> {
    let iface = &cfg.interface.name;

    if !link_exists(iface) {
        run("ip", &["link", "add", "dev", iface, "type", "wireguard"])
            .with_ctx(|| format!("create interface {iface}"))?;
    }

    configure_device(cfg)?;

    run(
        "ip",
        &["address", "replace", &cfg.interface.address, "dev", iface],
    )
    .ctx("assign address")?;

    if cfg.interface.mtu > 0 {
        run(
            "ip",
            &[
                "link",
                "set",
                "dev",
                iface,
                "mtu",
                &cfg.interface.mtu.to_string(),
            ],
        )
        .ctx("set mtu")?;
    }

    run("ip", &["link", "set", "dev", iface, "up"]).ctx("set interface up")?;

    routes(cfg)
}

/// Route what a peer carries beyond the tunnel network - the
/// destinations of a bastion ([`crate::config::Config::gateway`]) -
/// through the tunnel, and drop the routes nothing asks for any more.
/// The tunnel network's own route comes with the address.
fn routes(cfg: &Config) -> Result<()> {
    let iface = &cfg.interface.name;
    let own = crate::net::Prefix::parse(&cfg.interface.address).ok();
    let wanted = extra_routes(cfg, own);

    // `ip route replace` marks its routes `proto boot`, the kernel's own
    // route is `proto kernel`: only the former are ours to drop.
    let out = Command::new("ip")
        .args(["-o", "route", "show", "dev", iface, "proto", "boot"])
        .output()
        .ctx("list the tunnel's routes")?;
    for line in String::from_utf8_lossy(&out.stdout).lines() {
        let Some(dest) = line.split_whitespace().next() else {
            continue;
        };
        let dest = if dest.contains('/') {
            dest.to_string()
        } else {
            format!("{dest}/32")
        };
        if !wanted.contains(&dest) {
            run("ip", &["route", "del", &dest, "dev", iface])
                .with_ctx(|| format!("drop the route to {dest}"))?;
        }
    }
    for dest in &wanted {
        run("ip", &["route", "replace", dest, "dev", iface])
            .with_ctx(|| format!("route {dest} through {iface}"))?;
    }
    Ok(())
}

/// The IPv4 allowed-ips of the peers that lie outside `own`, the tunnel
/// network, deduplicated. A bastion's destinations are left out: only
/// some of their ports go through the tunnel, and [`crate::steer`]
/// routes those.
fn extra_routes(cfg: &Config, own: Option<crate::net::Prefix>) -> Vec<String> {
    let steered: Vec<String> = cfg
        .peers
        .iter()
        .flat_map(|p| &p.gateway)
        .filter_map(|g| crate::config::parse_gateway(g).ok())
        .map(|g| g.cidr())
        .collect();
    let mut wanted: Vec<String> = Vec::new();
    for cidr in cfg.peers.iter().flat_map(|p| &p.allowed_ips) {
        if steered.contains(cidr) {
            continue;
        }
        let Ok(prefix) = crate::net::Prefix::parse(cidr) else {
            continue; // IPv6, or not a CIDR
        };
        let (ip, _) = crate::net::parse_cidr(cidr).expect("parsed above");
        let std::net::IpAddr::V4(v4) = ip else {
            continue;
        };
        if own.is_some_and(|o| o.contains(v4) && o.bits() <= prefix.bits()) {
            continue;
        }
        if !wanted.contains(cidr) {
            wanted.push(cidr.clone());
        }
    }
    wanted
}

/// Remove the WireGuard interface. A no-op if it does not exist.
pub fn down(iface: &str) -> Result<()> {
    if !link_exists(iface) {
        return Ok(());
    }
    run("ip", &["link", "del", "dev", iface]).with_ctx(|| format!("delete interface {iface}"))?;
    Ok(())
}

/// The output of `wg show <iface>`. The output is returned even when the
/// command fails, since that is what `uc net mesh status` wants to show.
pub fn status(iface: &str) -> (String, Result<()>) {
    match Command::new("wg").args(["show", iface]).output() {
        Ok(out) => {
            let mut text = String::from_utf8_lossy(&out.stdout).into_owned();
            text.push_str(&String::from_utf8_lossy(&out.stderr));
            if out.status.success() {
                (text, Ok(()))
            } else {
                (text, Err(crate::err!("wg show {iface}: {}", out.status)))
            }
        }
        Err(e) => (String::new(), Err(crate::err!("wg show {iface}: {e}"))),
    }
}

fn configure_device(cfg: &Config) -> Result<()> {
    let priv_key = keys::private_key()
        .ctx("load private key")?
        .ok_or_else(|| crate::err!("no private key at {}", keys::PRIVATE_KEY_PATH))?;

    // One directory for every key file this call needs; dropping it
    // wipes them all, whichever step failed.
    let dir = tempfile::Builder::new()
        .prefix("uc-net-mesh-key-")
        .tempdir()
        .ctx("create temp key directory")?;

    let mut args: Vec<String> = vec![
        "set".into(),
        cfg.interface.name.clone(),
        "private-key".into(),
        write_temp_key(&dir, "private", &priv_key)?,
    ];
    if cfg.interface.listen_port > 0 {
        args.push("listen-port".into());
        args.push(cfg.interface.listen_port.to_string());
    }

    for (i, p) in cfg.peers.iter().enumerate() {
        args.push("peer".into());
        args.push(p.public_key.clone());

        if !p.preshared_key.is_empty() {
            args.push("preshared-key".into());
            args.push(write_temp_key(&dir, &format!("psk-{i}"), &p.preshared_key)?);
        }
        if !p.allowed_ips.is_empty() {
            args.push("allowed-ips".into());
            args.push(p.allowed_ips.join(","));
        }
        if !p.endpoint.is_empty() {
            args.push("endpoint".into());
            args.push(p.endpoint.clone());
        }
        if p.persistent_keepalive > 0 {
            args.push("persistent-keepalive".into());
            args.push(p.persistent_keepalive.to_string());
        }
    }

    let argv: Vec<&str> = args.iter().map(String::as_str).collect();
    run("wg", &argv).ctx("configure wireguard device")?;
    Ok(())
}

/// Write key material to a 0600 file owned by the current process so
/// wg(8) can read it without the secret ever appearing in the process
/// argument list (visible via ps/proc to other users).
fn write_temp_key(dir: &TempDir, name: &str, key: &str) -> Result<String> {
    let path = dir.path().join(name);
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&path)
        .ctx("create temp key file")?;
    f.write_all(format!("{key}\n").as_bytes())
        .ctx("write temp key file")?;
    f.sync_all().ctx("write temp key file")?;
    Ok(path.to_string_lossy().into_owned())
}

fn link_exists(iface: &str) -> bool {
    Command::new("ip")
        .args(["link", "show", "dev", iface])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

/// Run a command, folding its combined output into the error message so
/// a failure says what the tool complained about.
pub fn run(name: &str, args: &[&str]) -> Result<()> {
    let out = Command::new(name)
        .args(args)
        .output()
        .with_ctx(|| format!("{name} {}", args.join(" ")))?;
    if out.status.success() {
        return Ok(());
    }
    let mut combined = String::from_utf8_lossy(&out.stdout).into_owned();
    combined.push_str(&String::from_utf8_lossy(&out.stderr));
    Err(crate::err!(
        "{name} {:?}: {}: {}",
        args,
        out.status,
        combined.trim()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{Interface, Peer};

    #[test]
    fn only_what_lies_beyond_the_tunnel_network_is_routed() {
        let cfg = Config {
            interface: Interface {
                name: "wg-uc".into(),
                address: "10.10.0.2/24".into(),
                listen_port: 51820,
                mtu: 0,
            },
            peers: vec![Peer {
                name: "bastion".into(),
                public_key: "k".into(),
                allowed_ips: vec![
                    "10.10.0.1/32".into(),
                    "203.0.113.5/32".into(),
                    "198.51.100.0/24".into(),
                ],
                ..Peer::default()
            }],
            ..Config::default()
        };
        let own = crate::net::Prefix::parse(&cfg.interface.address).ok();
        assert_eq!(
            extra_routes(&cfg, own),
            ["203.0.113.5/32", "198.51.100.0/24"]
        );
    }

    #[test]
    fn a_bastions_destinations_are_left_to_steering() {
        let cfg = Config {
            interface: Interface {
                name: "wg-uc".into(),
                address: "10.10.0.2/24".into(),
                listen_port: 51820,
                mtu: 0,
            },
            peers: vec![Peer {
                name: "bastion".into(),
                public_key: "k".into(),
                allowed_ips: vec![
                    "10.10.0.1/32".into(),
                    "203.0.113.5/32".into(),
                    "198.51.100.0/24".into(),
                ],
                gateway: vec!["tcp:22:203.0.113.5".into()],
                ..Peer::default()
            }],
            ..Config::default()
        };
        let own = crate::net::Prefix::parse(&cfg.interface.address).ok();
        assert_eq!(extra_routes(&cfg, own), ["198.51.100.0/24"]);
    }
}
