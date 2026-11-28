// License-Identifier: HGL
// Copyright (C) The Usecode Authors (see AUTHORS)

//! Steering a bastion's ports through the tunnel, on the members that
//! use the bastion.
//!
//! A bastion passes on some ports of some addresses
//! ([`crate::config::Config::gateway`]), e.g. SSH and the Kubernetes API
//! of the cluster's nodes. Only those go through the tunnel: the same
//! nodes also serve websites, mail and DNS, which this host keeps
//! reaching the usual way. So instead of a route to the whole address,
//! traffic to a passed-on protocol and port is marked ([`MARK`]) and the
//! mark has a routing table of its own ([`TABLE`]) that sends it into
//! the tunnel. It leaves with this host's tunnel address, which is what
//! the bastion passes on and what its replies come back to.
//!
//! Everything lives in chains this module owns, a rule and a table, so
//! it is rebuilt without touching anything else on the host.

use std::fs;

use crate::config::{Config, Gateway};
use crate::error::{Context, Result};
use crate::wg::run;

/// The packet mark, one bit of its own: Kubernetes, Docker and
/// Tailscale use other bits.
pub const MARK: &str = "0x10000000/0x10000000";

/// [`MARK`]'s bit, for saving it to and restoring it from the connection.
const MASK: &str = "0x10000000";

/// The routing table the marked traffic looks up.
pub const TABLE: &str = "51820";

/// The priority of the rule pointing at [`TABLE`], ahead of the ones
/// Tailscale adds (5210 and up).
const PRIORITY: &str = "5100";

/// mangle: marks what goes to a bastion's ports. Hooked into OUTPUT (this
/// host's own traffic) and PREROUTING (what it routes, e.g. containers).
const MARK_CHAIN: &str = "UC_DAEMON_STEER";
/// nat/POSTROUTING: gives marked traffic the tunnel address.
const NAT_CHAIN: &str = "UC_DAEMON_STEER_NAT";

/// Bring the marking, the table and the rule to what `cfg`'s peers
/// pass on; with nothing to steer, take them away.
pub fn apply(cfg: &Config) -> Result<()> {
    flush()?;
    let steered = cfg.steered()?;
    if steered.is_empty() {
        return Ok(());
    }
    let iface = cfg.interface.name.as_str();

    for (table, chain) in [("mangle", MARK_CHAIN), ("nat", NAT_CHAIN)] {
        run("iptables", &["-t", table, "-N", chain])
            .with_ctx(|| format!("create chain {chain}"))?;
    }
    for hook in hooks(iface) {
        let argv: Vec<&str> = hook.iter().map(String::as_str).collect();
        run("iptables", &argv).ctx("hook the steering chains")?;
    }
    for rule in rules(iface, &steered) {
        let argv: Vec<&str> = rule.iter().map(String::as_str).collect();
        run("iptables", &argv).ctx("steering rule")?;
    }

    let mut cidrs: Vec<String> = steered.iter().map(Gateway::cidr).collect();
    cidrs.sort();
    cidrs.dedup();
    for cidr in &cidrs {
        run(
            "ip",
            &["route", "replace", cidr, "dev", iface, "table", TABLE],
        )
        .with_ctx(|| format!("route {cidr} through {iface} in table {TABLE}"))?;
    }
    run(
        "ip",
        &[
            "rule", "add", "fwmark", MARK, "lookup", TABLE, "priority", PRIORITY,
        ],
    )
    .ctx("add the steering rule")?;

    // Replies come in on the tunnel from addresses the main table routes
    // elsewhere; strict reverse-path filtering would drop them.
    let rp = format!("/proc/sys/net/ipv4/conf/{iface}/rp_filter");
    if fs::read_to_string(&rp).is_ok_and(|v| v.trim() == "1") {
        fs::write(&rp, "2").with_ctx(|| format!("write {rp}"))?;
    }
    Ok(())
}

/// Remove the chains, the rule and the table. A no-op when nothing was
/// ever applied.
pub fn flush() -> Result<()> {
    for (table, builtin, chain) in [
        ("mangle", "OUTPUT", MARK_CHAIN),
        ("mangle", "PREROUTING", MARK_CHAIN),
        ("nat", "POSTROUTING", NAT_CHAIN),
    ] {
        unhook(table, builtin, chain);
    }
    for (table, chain) in [("mangle", MARK_CHAIN), ("nat", NAT_CHAIN)] {
        let _ = run("iptables", &["-t", table, "-F", chain]);
        let _ = run("iptables", &["-t", table, "-X", chain]);
    }
    while run("ip", &["rule", "del", "priority", PRIORITY]).is_ok() {}
    let _ = run("ip", &["route", "flush", "table", TABLE]);
    Ok(())
}

/// Delete every jump from `builtin` to `chain`, however it was written
/// (the tunnel's name may have changed since).
fn unhook(table: &str, builtin: &str, chain: &str) {
    let Ok(out) = std::process::Command::new("iptables")
        .args(["-t", table, "-S", builtin])
        .output()
    else {
        return;
    };
    let jump = format!("-j {chain}");
    for line in String::from_utf8_lossy(&out.stdout).lines() {
        if !line.trim_end().ends_with(&jump) {
            continue;
        }
        let Some(spec) = line.strip_prefix("-A ") else {
            continue;
        };
        let mut argv = vec!["-t", table, "-D"];
        argv.extend(spec.split_whitespace());
        let _ = run("iptables", &argv);
    }
}

/// The jumps into this module's chains. `iface` is the tunnel; traffic
/// coming out of it is the bastion's to pass on, never ours to steer.
fn hooks(iface: &str) -> Vec<Vec<String>> {
    let hooks = [
        vec!["-t", "mangle", "-A", "OUTPUT", "-j", MARK_CHAIN],
        vec![
            "-t",
            "mangle",
            "-A",
            "PREROUTING",
            "!",
            "-i",
            iface,
            "-j",
            MARK_CHAIN,
        ],
        vec!["-t", "nat", "-A", "POSTROUTING", "-j", NAT_CHAIN],
    ];
    hooks
        .iter()
        .map(|h| h.iter().map(|s| s.to_string()).collect())
        .collect()
}

/// The marking rules and the masquerade. Only a new connection to a
/// passed-on port is marked; the connection keeps the mark (connmark),
/// so its later packets follow it, and connections that were open before
/// the steering began carry on the way they started.
fn rules(iface: &str, steered: &[Gateway]) -> Vec<Vec<String>> {
    let words = |parts: &[&str]| parts.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    let connmark = |op: &str| {
        words(&[
            "-t", "mangle", "-A", MARK_CHAIN, "-j", "CONNMARK", op, "--nfmask", MASK, "--ctmask",
            MASK,
        ])
    };
    let mut rules = vec![connmark("--restore-mark")];
    for g in steered {
        rules.push(words(&[
            "-t",
            "mangle",
            "-A",
            MARK_CHAIN,
            "-m",
            "conntrack",
            "--ctstate",
            "NEW",
            "-d",
            &g.destination,
            "-p",
            &g.proto,
            "--dport",
            &g.port,
            "-j",
            "MARK",
            "--set-xmark",
            MARK,
        ]));
    }
    let mut save = vec![
        "-t", "mangle", "-A", MARK_CHAIN, "-m", "mark", "--mark", MARK,
    ];
    save.extend([
        "-j",
        "CONNMARK",
        "--save-mark",
        "--nfmask",
        MASK,
        "--ctmask",
        MASK,
    ]);
    rules.push(words(&save));
    rules.push(words(&[
        "-t",
        "nat",
        "-A",
        NAT_CHAIN,
        "-o",
        iface,
        "-m",
        "mark",
        "--mark",
        MARK,
        "-j",
        "MASQUERADE",
    ]));
    rules
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::parse_gateway;

    #[test]
    fn only_the_passed_on_ports_are_marked() {
        let steered = vec![
            parse_gateway("tcp:22:203.0.113.5").unwrap(),
            parse_gateway("tcp:6443:203.0.113.5").unwrap(),
        ];
        let rules: Vec<String> = rules("wg-uc", &steered)
            .iter()
            .map(|r| r.join(" "))
            .collect();
        assert_eq!(
            rules,
            [
                "-t mangle -A UC_DAEMON_STEER -j CONNMARK --restore-mark --nfmask 0x10000000 \
                 --ctmask 0x10000000",
                "-t mangle -A UC_DAEMON_STEER -m conntrack --ctstate NEW -d 203.0.113.5 -p tcp \
                 --dport 22 -j MARK --set-xmark 0x10000000/0x10000000",
                "-t mangle -A UC_DAEMON_STEER -m conntrack --ctstate NEW -d 203.0.113.5 -p tcp \
                 --dport 6443 -j MARK --set-xmark 0x10000000/0x10000000",
                "-t mangle -A UC_DAEMON_STEER -m mark --mark 0x10000000/0x10000000 -j CONNMARK \
                 --save-mark --nfmask 0x10000000 --ctmask 0x10000000",
                "-t nat -A UC_DAEMON_STEER_NAT -o wg-uc -m mark --mark 0x10000000/0x10000000 -j \
                 MASQUERADE",
            ]
        );
    }

    #[test]
    fn what_comes_out_of_the_tunnel_is_not_steered() {
        let hooks: Vec<String> = hooks("wg-uc").iter().map(|h| h.join(" ")).collect();
        assert!(hooks.contains(&"-t mangle -A PREROUTING ! -i wg-uc -j UC_DAEMON_STEER".into()));
    }
}
