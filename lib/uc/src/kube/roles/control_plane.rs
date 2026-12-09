// License-Identifier: HGL
// Copyright (C) The Usecode Authors (see AUTHORS)

//! `control_plane`: a check that nobody on the internet can talk to the
//! cluster's control plane (milestone "No internet access to k8s
//! control-plane", ADR-0001). It changes nothing; it fails when the
//! control plane answers the internet, so `uc kube sync -C` says so.
//!
//! * The API (6443): each controller's usecode daemon notes on its node
//!   whether the API takes the internet or only the nodes and the bastion
//!   (`usecode.dev/api-from`, `open` or `locked`). A probe from here would
//!   prove nothing: from a mesh member 6443 goes through the bastion,
//!   which is let in.
//! * The kubelet (10250) and etcd (2379-2380): probed on every node's
//!   public addresses from this machine, which is not a node. Those ports
//!   aren't steered through the bastion, so this is a probe from outside.
//!   A node's public address is one it reports itself, or that of the
//!   Hetzner Cloud server it runs on (a node in the mesh reports its mesh
//!   address only).

use crate::configure::ctx::Ctx;
use crate::configure::engine::{Outcome, Plan, Task};
use crate::kube::cluster::{API_FROM_ANNOTATION, API_LOCKED, Cluster, Node};
use crate::kube::roles::hcloud_csi::{self, PROVIDER, PROVIDER_KEY};
use crate::vm::HetznerServer;
use anyhow::{Result, bail};
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

/// The ports nobody but the nodes reaches: the kubelet's and etcd's.
const PORTS: [u16; 3] = [10250, 2379, 2380];

/// How long a probe waits for an answer. The firewall drops what it
/// doesn't let in, so a closed port is one that times out.
const PROBE_TIMEOUT: Duration = Duration::from_secs(3);

pub fn tasks(plan: &mut Plan, cluster: &Arc<Cluster>) {
    let c = cluster.clone();
    plan.add(
        Task::new(
            "control_plane/closed",
            "Check the control plane is closed to the internet",
        )
        .tags(&["security"])
        .run(move |ctx| async move { closed(&ctx, &c).await }),
    );
}

async fn closed(ctx: &Ctx, cluster: &Arc<Cluster>) -> Result<Outcome> {
    let mut problems = api_problems(&cluster.nodes);

    let mut probes = tokio::task::JoinSet::new();
    let mut unprobed = Vec::new();
    for (name, addrs) in public_nodes(ctx, cluster).await? {
        if addrs.is_empty() {
            unprobed.push(name.clone());
        }
        for addr in addrs {
            for port in PORTS {
                let name = name.clone();
                probes.spawn(async move {
                    let at = SocketAddr::new(addr, port);
                    (name, at, answers(at).await)
                });
            }
        }
    }
    let mut answered = Vec::new();
    let mut probed = 0;
    while let Some(probe) = probes.join_next().await {
        let (name, at, open) = probe?;
        probed += 1;
        if open {
            answered.push(format!("{name}: {at} answers the internet"));
        }
    }
    answered.sort();
    problems.extend(answered);

    let controllers = cluster.nodes.iter().filter(|n| n.control_plane).count();
    ctx.note(&format!(
        "API (6443) of {controllers} controller(s) by what their daemons say; \
         kubelet and etcd ({}) probed at {probed} address:port(s) from here",
        PORTS.map(|p| p.to_string()).join(", ")
    ));
    if !unprobed.is_empty() {
        ctx.note(&format!(
            "warning: no public address known for {}, not probed",
            unprobed.join(", ")
        ));
    }
    if problems.is_empty() {
        ctx.note("the control plane is closed to the internet");
        return Ok(Outcome::Ok);
    }
    bail!(
        "the control plane isn't shown closed to the internet:\n- {}",
        problems.join("\n- ")
    )
}

/// Every node with the addresses the internet reaches it at, none for a
/// node whose public address isn't known. The Hetzner API is asked only
/// when a node doesn't report one itself.
pub(crate) async fn public_nodes(
    ctx: &Ctx,
    cluster: &Arc<Cluster>,
) -> Result<Vec<(String, Vec<IpAddr>)>> {
    let ask = cluster
        .nodes
        .iter()
        .any(|n| public_addresses(n, &[]).is_empty());
    let servers = if ask {
        let c = cluster.clone();
        match tokio::task::spawn_blocking(move || hcloud_csi::hetzner_servers(&c)).await? {
            Ok(servers) => servers,
            Err(e) => {
                ctx.note(&format!(
                    "warning: no Hetzner Cloud servers to find the nodes' public addresses by ({e})"
                ));
                Vec::new()
            }
        }
    } else {
        Vec::new()
    };
    Ok(cluster
        .nodes
        .iter()
        .map(|n| (n.name.clone(), public_addresses(n, &servers)))
        .collect())
}

/// Whether `at` takes a connection within [`PROBE_TIMEOUT`].
pub(crate) async fn answers(at: SocketAddr) -> bool {
    tokio::time::timeout(PROBE_TIMEOUT, tokio::net::TcpStream::connect(at))
        .await
        .is_ok_and(|r| r.is_ok())
}

/// The controllers whose API isn't locked, by what their daemons note.
fn api_problems(nodes: &[Node]) -> Vec<String> {
    nodes
        .iter()
        .filter(|n| n.control_plane)
        .filter_map(|n| match n.annotations.get(API_FROM_ANNOTATION) {
            Some(state) if state == API_LOCKED => None,
            Some(_) => Some(format!(
                "{}: its API (6443) answers the internet; `uc kube lock {0}` (and its firewall on)",
                n.name
            )),
            None => Some(format!(
                "{}: its daemon doesn't say whether its API (6443) is locked; \
                 `uc daemon install {0}` brings one that does",
                n.name
            )),
        })
        .collect()
}

/// Where the internet reaches `node`: the public addresses it reports,
/// and that of the Hetzner Cloud server it runs on, found by one of its
/// addresses, or by name when it's labelled a Hetzner node.
fn public_addresses(node: &Node, servers: &[HetznerServer]) -> Vec<IpAddr> {
    let mut addrs: Vec<IpAddr> = node
        .addresses
        .iter()
        .filter_map(|a| a.parse().ok())
        .filter(is_public)
        .collect();
    let hetzner = node.label(PROVIDER_KEY) == Some(PROVIDER);
    let server = servers.iter().find(|s| {
        s.ipv4
            .as_ref()
            .is_some_and(|ip| node.addresses.contains(ip))
            || (hetzner && s.name == node.name)
    });
    if let Some(ip) = server.and_then(|s| s.ipv4.as_ref()?.parse().ok())
        && is_public(&ip)
        && !addrs.contains(&ip)
    {
        addrs.push(ip);
    }
    addrs
}

/// Whether the internet can reach `ip`: not private, shared (CGNAT),
/// loopback, link-local or unique-local.
fn is_public(ip: &IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let [a, b, ..] = v4.octets();
            !(v4.is_private()
                || v4.is_loopback()
                || v4.is_link_local()
                || v4.is_unspecified()
                || v4.is_broadcast()
                || (a == 100 && (64..128).contains(&b)))
        }
        IpAddr::V6(v6) => {
            let first = v6.segments()[0];
            !(v6.is_loopback()
                || v6.is_unspecified()
                || (first & 0xfe00) == 0xfc00
                || (first & 0xffc0) == 0xfe80)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kube::cluster::CONTROL_PLANE;

    fn node(name: &str, control: bool, addresses: &[&str], api: Option<&str>) -> Node {
        let mut n = Node {
            name: name.into(),
            control_plane: control,
            addresses: addresses.iter().map(|a| a.to_string()).collect(),
            ..Node::default()
        };
        if control {
            n.labels.insert(CONTROL_PLANE.into(), "true".into());
        }
        if let Some(state) = api {
            n.annotations
                .insert(API_FROM_ANNOTATION.into(), state.into());
        }
        n
    }

    #[test]
    fn an_open_or_unknown_api_is_a_problem() {
        let nodes = [
            node("cp-1", true, &[], Some("locked")),
            node("cp-2", true, &[], Some("open")),
            node("cp-3", true, &[], None),
            node("w-1", false, &[], None),
        ];
        let problems = api_problems(&nodes);
        assert_eq!(problems.len(), 2, "{problems:?}");
        assert!(problems[0].starts_with("cp-2:") && problems[0].contains("uc kube lock cp-2"));
        assert!(problems[1].starts_with("cp-3:") && problems[1].contains("doesn't say"));
    }

    #[test]
    fn mesh_and_private_addresses_are_not_probed() {
        let n = node(
            "cp-1",
            true,
            &["10.10.0.2", "100.64.0.9", "fd00::2", "cp-1"],
            None,
        );
        assert!(public_addresses(&n, &[]).is_empty());
        let n = node("w-1", false, &["203.0.113.7", "2001:db8::7"], None);
        assert_eq!(
            public_addresses(&n, &[]),
            [
                "203.0.113.7".parse::<IpAddr>().unwrap(),
                "2001:db8::7".parse().unwrap()
            ]
        );
    }

    #[test]
    fn a_mesh_node_is_probed_at_its_hetzner_servers_address() {
        let servers = [
            HetznerServer {
                name: "cp-1".into(),
                location: "fsn1".into(),
                ipv4: Some("198.51.100.2".into()),
            },
            HetznerServer {
                name: "w-1".into(),
                location: "fsn1".into(),
                ipv4: Some("198.51.100.3".into()),
            },
        ];
        let mut cp = node("cp-1", true, &["10.10.0.2"], None);
        // Not labelled a Hetzner node: a server of the same name may be
        // another provider's.
        assert!(public_addresses(&cp, &servers).is_empty());
        cp.labels.insert(PROVIDER_KEY.into(), PROVIDER.into());
        assert_eq!(
            public_addresses(&cp, &servers),
            ["198.51.100.2".parse::<IpAddr>().unwrap()]
        );
        // Found by its address, once.
        let w = node("worker-x", false, &["198.51.100.3"], None);
        assert_eq!(
            public_addresses(&w, &servers),
            ["198.51.100.3".parse::<IpAddr>().unwrap()]
        );
    }
}
