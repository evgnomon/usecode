// License-Identifier: HGL
// Copyright (C) The Usecode Authors (see AUTHORS)

//! The host firewall, as a daemon module.
//!
//! By default a host closes every inbound port except SSH: the settings
//! file [`crate::firewall::SETTINGS_PATH`] does not have to exist for the
//! policy to be in force. It is read here, turned into one iptables chain
//! ([`crate::firewall::CHAIN`]) the module owns in both IPv4 and IPv6,
//! and reapplied whenever the file or the mesh config changes. `uc net
//! firewall` writes the file on the host and reloads the daemon, which
//! converges this module.
//!
//! A host that is in the mesh keeps working: the WireGuard listen port
//! and the tunnel interface are always allowed, next to SSH. So does a
//! Kubernetes controller: while `uc kube` has one on the host, its API,
//! its pods and its fellow controllers are let in too.
//!
//! A host behind a bastion lets SSH in from the bastion only: `uc net
//! mesh apply` puts the bastion's address in the settings
//! ([`crate::firewall::Settings::ssh_via`]) when its gateway passes SSH
//! on to the host.
//!
//! Sources may be DNS names (a home router's DDNS name): every tick the
//! module resolves them again, and when what they point at moved, the
//! rules follow within a minute. A name that doesn't resolve for a while
//! keeps the addresses it had, so a DNS hiccup doesn't lock anyone out.
//!
//! The module also makes sure nothing else on the host will flush the
//! rules out from under it: because iptables here is the nftables
//! backend, an enabled `nftables.service` (which loads a config that
//! usually starts with `flush ruleset`) would wipe them, so it is
//! disabled. The daemon is the firewall's owner now, and reapplies on
//! every boot.
//!
//! When the daemon stops, the module takes its chain away, so a host
//! whose daemon won't come back can't lock anyone out - unless the
//! settings keep it ([`crate::firewall::Settings::keep_on_stop`], for a
//! bastion): then the rules stay in force, as iptables state, through a
//! crash or the restart of `uc daemon install`, and the daemon rebuilds
//! them when it starts again. The mesh module keeps the tunnel up with
//! them, so SSH over the mesh still works.
//!
//! On a node of a cluster with untrusted zones (workspaces, CI), the module
//! also keeps those zones' pods off the nodes: the pod guard
//! ([`crate::firewall::guard_pods`]), two chains in the `mangle` table
//! from the pod ranges `uc kube` delivers. It is on whether the inbound
//! policy is or not, and stays when the daemon stops: it can't lock
//! anyone out, and a stopped daemon is no reason to let the pods in.
//!
//! A reboot clears iptables, so until the daemon's first pass after one
//! the host has no rules. That window is left open on purpose: it is the
//! seconds between the network coming up and the daemon starting, nothing
//! listens on the WireGuard port before the daemon brings the tunnel up,
//! and SSH takes keys only (the ssh module's drop-in is on disk). Closing
//! it would mean starting the daemon before the network, where the mesh
//! and the DNS names among the sources can't converge.

use std::collections::BTreeMap;
use std::fs;
use std::process::Command;
use std::time::SystemTime;

use crate::config::{self, Config};
use crate::daemon::{Module, host};
use crate::error::Result;
use crate::firewall::{self as fw, Settings};
use crate::kube;

#[derive(Default)]
pub struct Firewall {
    /// The settings and config as they were when the firewall last
    /// converged; `None` while it hasn't, so every tick tries again.
    converged: Option<Stamp>,
    /// The addresses each DNS name among the sources had when it last
    /// resolved.
    resolved: BTreeMap<String, Vec<String>>,
    /// Whether the settings kept the rules on stop when last read.
    keep: bool,
}

impl Module for Firewall {
    fn name(&self) -> &'static str {
        "firewall"
    }

    fn reconcile(&mut self, force: bool) -> Result<()> {
        let settings = Settings::load(fw::SETTINGS_PATH)?;
        self.keep = settings.kept_on_stop();
        let cfg = Config::load(config::DEFAULT_PATH)?;
        self.resolve(&settings.names(&cfg));
        let stamp = Stamp::now(self.resolved.clone());
        if !force && self.converged.as_ref() == Some(&stamp) {
            return Ok(());
        }
        self.converged = None;

        // The pod guard goes with k3s, firewall on or off.
        let kube = kube::Settings::load(kube::SETTINGS_PATH)?;
        if !kube.untrusted_pods.is_empty() {
            fw::prepare()?;
        }
        let guarded = fw::guard_pods(&kube)?;
        if guarded > 0 {
            eprintln!(
                "firewall: pods of the untrusted zones ({}) kept off the nodes and the metadata address, {guarded} rule(s)",
                kube.untrusted_pods.join(", ")
            );
        }

        if !settings.enabled {
            fw::flush()?;
            self.converged = Some(stamp);
            if force {
                eprintln!("firewall: off");
            }
            return Ok(());
        }

        fw::prepare()?;
        yield_conflicting_managers()?;
        let ssh = fw::ssh_port(&settings);
        let concrete = settings.concrete(&cfg, |name| {
            self.resolved.get(name).cloned().unwrap_or_default()
        });
        fw::apply(&concrete, ssh, &cfg, &kube)?;

        self.converged = Some(stamp);
        let from = match settings.ssh_sources() {
            None => "anyone".to_string(),
            Some(_) if !settings.ssh_via.is_empty() => {
                format!("the bastion {} only", settings.ssh_via.join(", "))
            }
            Some([]) => "the mesh and the nodes only".to_string(),
            Some(sources) => sources.join(", "),
        };
        let wg = match (&settings.wg_from, cfg.mesh_enabled()) {
            (Some(sources), true) => {
                format!(", wireguard from {}", described(sources, &self.resolved))
            }
            _ => String::new(),
        };
        let kept = if settings.keep_on_stop {
            ", kept when the daemon stops"
        } else {
            ""
        };
        eprintln!(
            "firewall: default-deny inbound (ipv4+ipv6), ssh {ssh} from {from}{wg}, {} extra rule(s){kept}",
            settings.allow.len()
        );
        Ok(())
    }

    fn stop(&mut self) -> Result<()> {
        // A bastion keeps its rules: opening it to anyone while the daemon
        // is away is the wrong way round there.
        if Settings::keep_on_stop_at(fw::SETTINGS_PATH, self.keep) {
            eprintln!("firewall: rules kept in force (keep_on_stop)");
            return Ok(());
        }
        // Else leave the host reachable if the daemon goes away: the
        // daemon is what keeps the rules current, and a stale
        // default-deny can lock you out of a host whose daemon will not
        // come back.
        fw::flush()
    }
}

impl Firewall {
    /// Look `names` up again, keeping the last answer of one that has
    /// none now, and forgetting names no longer asked for.
    fn resolve(&mut self, names: &[String]) {
        self.resolved.retain(|name, _| names.contains(name));
        for name in names {
            let now = fw::resolve(name);
            match (now.is_empty(), self.resolved.get(name)) {
                (true, Some(last)) => {
                    eprintln!(
                        "firewall: {name} doesn't resolve now; keeping {}",
                        last.join(", ")
                    );
                }
                (true, None) => {
                    eprintln!("firewall: {name} doesn't resolve; it lets nobody in yet")
                }
                (false, Some(last)) if *last == now => {}
                (false, last) => {
                    if let Some(last) = last {
                        eprintln!(
                            "firewall: {name} moved from {} to {}",
                            last.join(", "),
                            now.join(", ")
                        );
                    }
                    self.resolved.insert(name.clone(), now);
                }
            }
        }
    }
}

/// Sources as the journal tells them: a name with the addresses it has.
fn described(sources: &[String], resolved: &BTreeMap<String, Vec<String>>) -> String {
    if sources.is_empty() {
        return "the mesh's members only".into();
    }
    sources
        .iter()
        .map(|s| match resolved.get(s) {
            Some(addrs) => format!("{s} ({})", addrs.join(", ")),
            None => s.clone(),
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// Units that would load a ruleset of their own and wipe this module's
/// chains at boot or on restart (the canonical `nftables.conf` starts with
/// `flush ruleset`). The daemon owns the firewall now, so turn them off.
/// Nothing to do when they aren't enabled, which is the usual case.
fn yield_conflicting_managers() -> Result<()> {
    for unit in ["nftables", "netfilter-persistent", "iptables"] {
        if !enabled(unit) {
            continue;
        }
        host::systemctl(&["disable", unit])?;
        eprintln!("firewall: disabled {unit} (the daemon owns the rules now)");
    }
    Ok(())
}

fn enabled(unit: &str) -> bool {
    Command::new("systemctl")
        .args(["is-enabled", unit])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

/// When the files the firewall depends on last changed, and what the
/// names among its sources resolved to.
#[derive(PartialEq, Eq)]
struct Stamp([Option<SystemTime>; 3], BTreeMap<String, Vec<String>>);

impl Stamp {
    fn now(resolved: BTreeMap<String, Vec<String>>) -> Stamp {
        let mtime = |p: &str| fs::metadata(p).and_then(|m| m.modified()).ok();
        Stamp(
            [
                mtime(fw::SETTINGS_PATH),
                mtime(config::DEFAULT_PATH),
                mtime(kube::SETTINGS_PATH),
            ],
            resolved,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_module_is_called_firewall() {
        assert_eq!(Firewall::default().name(), "firewall");
    }
}
