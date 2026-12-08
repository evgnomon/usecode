// License-Identifier: HGL
// Copyright (C) The Usecode Authors (see AUTHORS)

//! `uc workspace` (`uc ws`): a dev container of your own on the cluster,
//! the Debian trixie image from `lib/base`, reached over SSH as you: the
//! same login name and uid you have on this machine, with sudo.
//!
//! Each workspace is a Deployment `ws-<name>` in the `workspace`
//! namespace with one pod, its home on a volume of its own, so stopping,
//! starting or a new image keeps what is in `/home`. Your public keys go
//! in a ConfigMap; a change to them restarts the pod to pick them up.
//!
//! A workspace runs code nobody vouched for, as root if it likes, so once
//! the cluster has a `workspace` zone (`uc kube enable HOST --zone
//! workspace`, ADR-0001) the pods run on its nodes and nowhere else: the
//! namespace is labelled `usecode.dev/zone=workspace`, which lets its pods
//! tolerate the zone's taint.
//!
//! Root in a workspace is not root on the node: the pod runs in a user
//! namespace of its own (`hostUsers: false`), mounts no service account
//! token, and the namespace enforces Pod Security `baseline`, so no host
//! namespaces, hostPath or privileged mode either.
//!
//! Nothing is open to the outside: SSH goes through
//! `kubectl port-forward` (`uc workspace proxy`, the ProxyCommand), so
//! whoever can reach the cluster with kubectl can reach their workspace
//! and no one else. Going out, [`network_policy`] lets a workspace reach
//! DNS, the internet and the edge's public ports, and nothing of the
//! cluster: no node, no other namespace's pods or Services, not the cloud's
//! metadata address. `uc ws up` and `uc kube sync` write it from the nodes
//! the cluster has at the time.

use anyhow::{Context, Result, bail};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::net::IpAddr;
use std::path::Path;

use crate::kube::cluster::{Node, ZONE_LABEL, ZONE_TAINT_KEY};
use crate::kube::roles::envoy_gateway::{
    CLASS as EDGE_CLASS, NAMESPACE as EDGE_NAMESPACE, OWNING_CLASS,
};

pub const NAMESPACE: &str = "workspace";
/// The login to `registry_host` the pods pull the image with.
pub const PULL_SECRET: &str = "registry";
/// The label every workspace object carries, with the workspace's name.
pub const LABEL: &str = "usecode.dev/workspace";
/// The annotation on the pods with the fingerprint of the keys.
const KEYS_FINGERPRINT: &str = "usecode.dev/keys-fingerprint";
pub const SSH_PORT: u16 = 22;
/// The zone (ADR-0001) the workspaces run in once the cluster has one:
/// its nodes are labelled [`ZONE_LABEL`]`=workspace` and tainted
/// [`ZONE_TAINT_KEY`]`=workspace:NoExecute`.
pub const ZONE: &str = "workspace";

/// Who you are in a workspace: the image's entrypoint makes this user.
#[derive(Debug, Clone, PartialEq)]
pub struct User {
    pub name: String,
    pub uid: u32,
}

/// You on this machine: `name`, else `$USER` (or `$LOGNAME`), with the
/// uid that owns `home`, so files you copy back and forth keep their owner.
pub fn local_user(home: &Path, name: Option<String>) -> Result<User> {
    use std::os::unix::fs::MetadataExt;
    let name = name
        .or_else(|| std::env::var("USER").ok())
        .or_else(|| std::env::var("LOGNAME").ok())
        .filter(|n| !n.is_empty())
        .context("USER is not set; pass --user")?;
    check_user(&name)?;
    let uid = std::fs::metadata(home)
        .with_context(|| format!("reading {}", home.display()))?
        .uid();
    // root's home on the laptop is no reason to be uid 0 in there.
    let uid = if uid == 0 { 1000 } else { uid };
    Ok(User { name, uid })
}

/// A login name useradd takes, and not root.
pub fn check_user(name: &str) -> Result<()> {
    let ok = name.len() <= 32
        && name
            .bytes()
            .next()
            .is_some_and(|b| b.is_ascii_lowercase() || b == b'_')
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
        && name != "root";
    if !ok {
        bail!(
            "'{name}' can't be the workspace user: pass --user with up to 32 lowercase letters, digits, _ and -"
        );
    }
    Ok(())
}

/// What `uc workspace up` makes.
#[derive(Debug, Clone)]
pub struct Spec {
    pub name: String,
    pub image: String,
    pub user: User,
    /// Whether the pods pull with [`PULL_SECRET`].
    pub pull_secret: bool,
    /// The home volume's size, e.g. `20Gi`.
    pub size: String,
    /// The storage class of the volume [default: the cluster's default].
    pub class: Option<String>,
    pub cpu: Option<String>,
    pub memory: Option<String>,
    /// Whether the cluster has a workspace [`ZONE`]: then the pod runs
    /// there and nowhere else.
    pub zoned: bool,
}

/// The namespace the workspaces live in, labelled with their zone so its
/// pods may tolerate the zone's taint (the cluster's admission policy
/// refuses that to any other namespace), and with Pod Security `baseline`
/// enforced: no host namespaces, no hostPath, no privileged mode.
pub fn namespace() -> Value {
    json!({
        "apiVersion": "v1",
        "kind": "Namespace",
        "metadata": {"name": NAMESPACE, "labels": {
            ZONE_TAINT_KEY: ZONE,
            "pod-security.kubernetes.io/enforce": "baseline",
            "pod-security.kubernetes.io/enforce-version": "latest",
        }},
    })
}

/// The name of [`network_policy`].
pub const POLICY: &str = "workspaces";

/// The ports of the edge a workspace reaches: HTTP, HTTPS, and git over
/// SSH when Forgejo serves it (`forgejo_ssh_port`).
pub fn edge_ports(forgejo_ssh: Option<u16>) -> Vec<u16> {
    let mut ports = vec![80, 443];
    ports.extend(forgejo_ssh.filter(|p| *p != 0));
    ports
}

/// The port an Envoy listens on for a Gateway listener on `port`: Envoy
/// Gateway moves the privileged ones up by 10000, so the proxies run
/// without NET_BIND_SERVICE.
fn envoy_port(port: u16) -> u16 {
    if port < 1024 { port + 10000 } else { port }
}

/// The addresses that aren't the internet: private, shared, link-local
/// (the metadata address) and loopback, IPv4 and IPv6.
const NOT_INTERNET_V4: [&str; 6] = [
    "10.0.0.0/8",
    "100.64.0.0/10",
    "127.0.0.0/8",
    "169.254.0.0/16",
    "172.16.0.0/12",
    "192.168.0.0/16",
];
const NOT_INTERNET_V6: [&str; 3] = ["::1/128", "fc00::/7", "fe80::/10"];

/// `addr` as a one-address CIDR, if it is an address and not a name.
fn host_cidr(addr: &str) -> Option<(bool, String)> {
    match addr.parse::<IpAddr>().ok()? {
        IpAddr::V4(a) => Some((false, format!("{a}/32"))),
        IpAddr::V6(a) => Some((true, format!("{a}/128"))),
    }
}

/// The workspaces' NetworkPolicy, default-deny both ways. Nothing comes in
/// over the pod network (`uc ws ssh` comes through `kubectl port-forward`,
/// which doesn't). Going out: DNS to CoreDNS, the internet but not any of
/// `nodes`' addresses, and the edge's `edge_ports`, at the Envoys and at
/// the addresses of the nodes they publish them on. So a workspace can apt,
/// git push and pull images like anything on the internet, and reaches no
/// node, no other namespace and not the metadata address.
pub fn network_policy(nodes: &[Node], edge_ports: &[u16]) -> Value {
    let mut v4 = BTreeSet::new();
    let mut v6 = BTreeSet::new();
    for (is6, cidr) in nodes
        .iter()
        .flat_map(|n| &n.addresses)
        .filter_map(|a| host_cidr(a))
    {
        if is6 { &mut v6 } else { &mut v4 }.insert(cidr);
    }
    let dual = nodes
        .iter()
        .flat_map(|n| &n.pod_cidrs)
        .any(|c| c.contains(':'));
    let block = |cidr: &str, fixed: &[&str], nodes: &BTreeSet<String>| {
        let except: Vec<String> = fixed
            .iter()
            .map(|c| c.to_string())
            .chain(nodes.iter().cloned())
            .collect();
        json!({"ipBlock": {"cidr": cidr, "except": except}})
    };
    let mut internet = vec![block("0.0.0.0/0", &NOT_INTERNET_V4, &v4)];
    if dual {
        internet.push(block("::/0", &NOT_INTERNET_V6, &v6));
    }

    // The edge runs on the ingress zone when there is one, else on the
    // workers, as `envoy_gateway` places it: not on a zone's tainted nodes.
    let ingress: Vec<&Node> = nodes.iter().filter(|n| n.ingress()).collect();
    let edge_nodes: Vec<&Node> = if ingress.is_empty() {
        nodes
            .iter()
            .filter(|n| !n.control_plane && n.taints.iter().all(|t| t.key != ZONE_TAINT_KEY))
            .collect()
    } else {
        ingress
    };
    let edge_hosts: BTreeSet<String> = edge_nodes
        .iter()
        .flat_map(|n| &n.addresses)
        .filter_map(|a| host_cidr(a))
        .filter(|(is6, _)| dual || !is6)
        .map(|(_, c)| c)
        .collect();
    let tcp = |ports: &mut dyn Iterator<Item = u16>| -> Vec<Value> {
        ports
            .map(|p| json!({"protocol": "TCP", "port": p}))
            .collect()
    };

    let mut egress = vec![
        json!({
            "to": [{
                "namespaceSelector": {"matchLabels": {"kubernetes.io/metadata.name": "kube-system"}},
                "podSelector": {"matchLabels": {"k8s-app": "kube-dns"}},
            }],
            "ports": [{"protocol": "UDP", "port": 53}, {"protocol": "TCP", "port": 53}],
        }),
        json!({"to": internet}),
        // A pod reaching a node's published port is sent straight on to an
        // Envoy by kube-proxy, so the policy sees the Envoy and its port.
        json!({
            "to": [{
                "namespaceSelector": {"matchLabels": {"kubernetes.io/metadata.name": EDGE_NAMESPACE}},
                "podSelector": {"matchLabels": {OWNING_CLASS: EDGE_CLASS}},
            }],
            "ports": tcp(&mut edge_ports.iter().map(|p| envoy_port(*p))),
        }),
    ];
    if !edge_hosts.is_empty() {
        let to: Vec<Value> = edge_hosts
            .iter()
            .map(|c| json!({"ipBlock": {"cidr": c}}))
            .collect();
        egress.push(json!({"to": to, "ports": tcp(&mut edge_ports.iter().copied())}));
    }
    json!({
        "apiVersion": "networking.k8s.io/v1",
        "kind": "NetworkPolicy",
        "metadata": {"name": POLICY, "namespace": NAMESPACE},
        "spec": {
            "podSelector": {},
            "policyTypes": ["Ingress", "Egress"],
            "egress": egress,
        },
    })
}

/// The name of a workspace's Deployment, Service, ConfigMap and volume.
pub fn object(name: &str) -> String {
    format!("ws-{name}")
}

/// The host name ssh and VS Code know the workspace by.
pub fn host_alias(name: &str) -> String {
    format!("uc-ws-{name}")
}

/// A workspace name has to make a DNS label once `ws-` is in front.
pub fn check_name(name: &str) -> Result<()> {
    let ok = !name.is_empty()
        && name.len() <= 50
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && !name.starts_with('-')
        && !name.ends_with('-');
    if !ok {
        bail!(
            "'{name}' can't be a workspace name: use up to 50 lowercase letters, digits and dashes"
        );
    }
    Ok(())
}

/// The public keys in `~/.ssh/*.pub`, or in `files` when given, one per
/// line. Hidden files are skipped, like the `._*.pub` macOS leaves behind
/// when copying a key.
pub fn authorized_keys(home: &Path, files: &[std::path::PathBuf]) -> Result<String> {
    let files = if files.is_empty() {
        let dir = home.join(".ssh");
        let mut found: Vec<_> = std::fs::read_dir(&dir)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|e| e == "pub"))
            .filter(|p| {
                !p.file_name()
                    .is_some_and(|n| n.as_encoded_bytes().starts_with(b"."))
            })
            .collect();
        found.sort();
        if found.is_empty() {
            bail!(
                "no public key in {}; make one with `ssh-keygen -t ed25519` or pass --key",
                dir.display()
            );
        }
        found
    } else {
        files.to_vec()
    };
    let mut keys = String::new();
    for file in &files {
        let text =
            std::fs::read_to_string(file).with_context(|| format!("reading {}", file.display()))?;
        for line in text.lines().map(str::trim) {
            if !line.is_empty() && !line.starts_with('#') {
                keys += line;
                keys.push('\n');
            }
        }
    }
    if keys.is_empty() {
        bail!("no keys in the public key files");
    }
    Ok(keys)
}

fn fingerprint(keys: &str) -> String {
    let hash = Sha256::digest(keys.as_bytes());
    hash[..8].iter().map(|b| format!("{b:02x}")).collect()
}

fn labels(name: &str) -> Value {
    json!({"app.kubernetes.io/name": "workspace", LABEL: name})
}

/// Everything `kubectl apply` keeps for a workspace, the volume aside,
/// which [`claim`] makes once.
pub fn manifests(spec: &Spec, keys: &str) -> Vec<Value> {
    let obj = object(&spec.name);
    let labels = labels(&spec.name);
    let keys_map = json!({
        "apiVersion": "v1",
        "kind": "ConfigMap",
        "metadata": {"name": obj, "namespace": NAMESPACE, "labels": labels},
        "data": {"authorized_keys": keys},
    });
    let mut requests = serde_json::Map::new();
    if let Some(cpu) = &spec.cpu {
        requests.insert("cpu".into(), json!(cpu));
    }
    if let Some(memory) = &spec.memory {
        requests.insert("memory".into(), json!(memory));
    }
    let mut pod = json!({
        // The prompt shows the workspace name, not the pod's generated one.
        "hostname": spec.name,
        "terminationGracePeriodSeconds": 10,
        // Root and sudo in here are an unprivileged uid on the node.
        "hostUsers": false,
        // Nothing in a workspace talks to the API as the workspace.
        "automountServiceAccountToken": false,
        // Nor needs to know the cluster's Services.
        "enableServiceLinks": false,
        "containers": [{
            "name": "workspace",
            "image": spec.image,
            "imagePullPolicy": if spec.image.ends_with(":latest") { "Always" } else { "IfNotPresent" },
            "env": [
                {"name": "USECODE_USER", "value": spec.user.name},
                {"name": "USECODE_UID", "value": spec.user.uid.to_string()},
            ],
            "ports": [{"name": "ssh", "containerPort": SSH_PORT}],
            "resources": {"requests": requests},
            "readinessProbe": {"tcpSocket": {"port": SSH_PORT}, "periodSeconds": 5},
            "volumeMounts": [
                {"name": "home", "mountPath": "/home"},
                {"name": "keys", "mountPath": "/etc/usecode", "readOnly": true},
            ],
        }],
        "volumes": [
            {"name": "home", "persistentVolumeClaim": {"claimName": obj}},
            {"name": "keys", "configMap": {"name": obj}},
        ],
    });
    if spec.pull_secret {
        pod["imagePullSecrets"] = json!([{"name": PULL_SECRET}]);
    }
    if spec.zoned {
        pod["nodeSelector"] = json!({ZONE_LABEL: ZONE});
        pod["tolerations"] = json!([{
            "key": ZONE_TAINT_KEY, "operator": "Equal", "value": ZONE, "effect": "NoExecute",
        }]);
    }
    let deployment = json!({
        "apiVersion": "apps/v1",
        "kind": "Deployment",
        "metadata": {"name": obj, "namespace": NAMESPACE, "labels": labels},
        "spec": {
            "replicas": 1,
            // One volume, one pod: the old one goes before the new one starts.
            "strategy": {"type": "Recreate"},
            "selector": {"matchLabels": {LABEL: spec.name}},
            "template": {
                "metadata": {
                    "labels": labels,
                    "annotations": {KEYS_FINGERPRINT: fingerprint(keys)},
                },
                "spec": pod,
            },
        },
    });
    let service = json!({
        "apiVersion": "v1",
        "kind": "Service",
        "metadata": {"name": obj, "namespace": NAMESPACE, "labels": labels},
        "spec": {
            "selector": {LABEL: spec.name},
            "ports": [{"name": "ssh", "port": SSH_PORT, "targetPort": "ssh"}],
        },
    });
    vec![keys_map, deployment, service]
}

/// The home volume of a workspace.
pub fn claim(spec: &Spec) -> Value {
    let mut claim = json!({
        "apiVersion": "v1",
        "kind": "PersistentVolumeClaim",
        "metadata": {"name": object(&spec.name), "namespace": NAMESPACE, "labels": labels(&spec.name)},
        "spec": {
            "accessModes": ["ReadWriteOnce"],
            "resources": {"requests": {"storage": spec.size}},
        },
    });
    if let Some(class) = &spec.class {
        claim["spec"]["storageClassName"] = json!(class);
    }
    claim
}

/// `word` as one word for sh, quoted only when it has to be.
pub fn sh_quote(word: &str) -> String {
    let plain = !word.is_empty()
        && word
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_./:@=+,".contains(&b));
    if plain {
        word.to_string()
    } else {
        format!("'{}'", word.replace('\'', r"'\''"))
    }
}

/// The ProxyCommand that reaches workspace `name` on `context`.
pub fn proxy_command(exe: &str, context: &str, name: &str) -> String {
    format!(
        "{} proxy --context {} {}",
        sh_quote(exe),
        sh_quote(context),
        sh_quote(name)
    )
}

/// The `~/.ssh/config` entry for workspace `name`: `ssh <name>` and
/// `ssh uc-ws-<name>` both reach it. The way in is the cluster's API over
/// TLS, so the workspace's host key is taken quietly the first time and
/// checked from then on.
pub fn ssh_config(name: &str, user: &str, proxy: &str) -> String {
    format!(
        "Host {name} {alias}\n  \
           HostName {alias}\n  \
           User {user}\n  \
           ProxyCommand {proxy}\n  \
           StrictHostKeyChecking accept-new\n  \
           LogLevel ERROR\n  \
           ServerAliveInterval 30\n",
        alias = host_alias(name)
    )
}

/// Where `uc workspace up` writes the entry, for `Include config.d/*` in
/// `~/.ssh/config`.
pub fn ssh_config_path(home: &Path, name: &str) -> std::path::PathBuf {
    home.join(".ssh/config.d")
        .join(format!("{}.conf", host_alias(name)))
}

/// Whether `~/.ssh/config` reads `~/.ssh/config.d`.
pub fn includes_config_d(config: &str) -> bool {
    config.lines().any(|l| {
        let mut words = l.split_whitespace();
        words
            .next()
            .is_some_and(|w| w.eq_ignore_ascii_case("include"))
            && words.any(|w| w.contains("config.d/"))
    })
}

/// What `uc workspace settings` prints: the ssh entry and how to open the
/// workspace in VS Code with it.
pub fn settings(name: &str, user: &str, context: &str, proxy: &str) -> String {
    let alias = host_alias(name);
    let entry = ssh_config(name, user, proxy);
    format!(
        "\
Workspace {name} on {context}

1. SSH

   `uc workspace up` puts this in ~/.ssh/config.d/{alias}.conf, which
   ~/.ssh/config reads with `Include config.d/*`:

{entry}
   Then `ssh {name}` gets you a shell as {user}, the same name you
   have here, with sudo. scp, rsync and
   `ssh -L 8080:localhost:8080 {name}` work as you'd expect.
   `uc forward ws/{name}` brings home whatever listens in it, as it
   opens, without ssh.
   `uc workspace ssh {name}` does the same without the config.

2. VS Code

   a. Install the \"Remote - SSH\" extension (ms-vscode-remote.remote-ssh):
        code --install-extension ms-vscode-remote.remote-ssh
   b. Command Palette (Ctrl+Shift+P) > \"Remote-SSH: Connect to Host...\"
      > {name}. VS Code puts its server in the workspace and you're
      working inside the dev container.
   c. File > Open Folder > /home/{user} (or a repository you cloned there).
      Extensions you install now install in the workspace.

   Or straight from a terminal:
        code --remote ssh-remote+{name} /home/{user}

   The workspace is the dev container: the terminal, the debugger and
   the language servers all run there, on the cluster, not on your laptop.
   Extensions you always want there go in your VS Code settings:
        \"remote.SSH.defaultExtensions\": [\"rust-lang.rust-analyzer\"]

Good to know

   - /home is the workspace's own volume: it stays when you stop, start or
     update the workspace. The rest of the container is new on each start,
     so install tools with sudo apt again, or keep them under ~.
   - `uc workspace stop {name}` frees the cluster while you're away;
     ssh says so if you connect to a stopped one.
   - Your keys are the ones from ~/.ssh/*.pub at `uc workspace up`; run it
     again after adding one.
"
    )
}

/// One row of `uc workspace ls`, from a Deployment.
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub name: String,
    pub state: String,
    pub image: String,
}

/// The workspaces in a `kubectl get deploy -o json` list.
pub fn rows(list: &Value) -> Vec<Row> {
    let mut rows: Vec<Row> = list["items"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|d| {
            let name = d["metadata"]["labels"][LABEL].as_str()?.to_string();
            let want = d["spec"]["replicas"].as_u64().unwrap_or(1);
            let ready = d["status"]["readyReplicas"].as_u64().unwrap_or(0);
            let state = match (want, ready) {
                (0, _) => "stopped",
                (_, 0) => "starting",
                _ => "running",
            };
            let image = d["spec"]["template"]["spec"]["containers"][0]["image"]
                .as_str()
                .unwrap_or_default()
                .to_string();
            Some(Row {
                name,
                state: state.into(),
                image,
            })
        })
        .collect();
    rows.sort_by(|a, b| a.name.cmp(&b.name));
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec() -> Spec {
        Spec {
            name: "ada".into(),
            image: "registry.example.com/usecode-base:latest".into(),
            user: User {
                name: "hg".into(),
                uid: 1001,
            },
            pull_secret: true,
            size: "20Gi".into(),
            class: None,
            cpu: Some("2".into()),
            memory: None,
            zoned: false,
        }
    }

    #[test]
    fn names() {
        assert!(check_name("ada").is_ok());
        assert!(check_name("ada-2").is_ok());
        for bad in ["", "Ada", "-a", "a-", "a_b", &"a".repeat(51)] {
            assert!(check_name(bad).is_err(), "{bad}");
        }
        assert_eq!(object("ada"), "ws-ada");
        assert_eq!(host_alias("ada"), "uc-ws-ada");
    }

    #[test]
    fn makes_the_objects() {
        let m = manifests(&spec(), "ssh-ed25519 AAAA ada\n");
        let kinds: Vec<_> = m.iter().map(|o| o["kind"].as_str().unwrap()).collect();
        assert_eq!(kinds, ["ConfigMap", "Deployment", "Service"]);
        assert_eq!(m[0]["data"]["authorized_keys"], "ssh-ed25519 AAAA ada\n");
        let pod = &m[1]["spec"]["template"]["spec"];
        assert_eq!(pod["hostname"], "ada");
        assert_eq!(pod["imagePullSecrets"][0]["name"], "registry");
        assert_eq!(pod["containers"][0]["imagePullPolicy"], "Always");
        assert_eq!(pod["containers"][0]["resources"]["requests"]["cpu"], "2");
        let env = &pod["containers"][0]["env"];
        assert_eq!(env[0], json!({"name": "USECODE_USER", "value": "hg"}));
        assert_eq!(env[1], json!({"name": "USECODE_UID", "value": "1001"}));
        assert_eq!(
            pod["volumes"][0]["persistentVolumeClaim"]["claimName"],
            "ws-ada"
        );
        assert_eq!(m[1]["spec"]["strategy"]["type"], "Recreate");
        assert_eq!(m[2]["spec"]["selector"][LABEL], "ada");
        assert!(claim(&spec())["spec"].get("storageClassName").is_none());
        // Root in here is not root on the node, and holds no token.
        assert_eq!(pod["hostUsers"], false);
        assert_eq!(pod["automountServiceAccountToken"], false);
        assert_eq!(pod["enableServiceLinks"], false);
        // Pod Security baseline lets it in, and holds the namespace to it.
        let labels = &namespace()["metadata"]["labels"];
        assert_eq!(labels["pod-security.kubernetes.io/enforce"], "baseline");
        for key in ["hostNetwork", "hostPID", "hostIPC"] {
            assert!(pod.get(key).is_none(), "{key}");
        }
        for v in pod["volumes"].as_array().unwrap() {
            assert!(v.get("hostPath").is_none());
        }
        assert!(pod["containers"][0].get("securityContext").is_none());
        // No zone, no placement.
        assert!(pod.get("nodeSelector").is_none());
        assert!(pod.get("tolerations").is_none());
    }

    #[test]
    fn with_a_workspace_zone_the_pod_runs_there_only() {
        let zoned = Spec {
            zoned: true,
            ..spec()
        };
        let m = manifests(&zoned, "");
        let pod = &m[1]["spec"]["template"]["spec"];
        assert_eq!(pod["nodeSelector"], json!({ZONE_LABEL: "workspace"}));
        assert_eq!(
            pod["tolerations"],
            json!([{"key": "usecode.dev/zone", "operator": "Equal",
                    "value": "workspace", "effect": "NoExecute"}])
        );
        // The namespace is what lets the pod tolerate the zone.
        assert_eq!(
            namespace()["metadata"]["labels"]["usecode.dev/zone"],
            "workspace"
        );
    }

    fn node(name: &str, addresses: &[&str], zone: Option<&str>, cp: bool) -> Node {
        let mut n = Node {
            name: name.into(),
            control_plane: cp,
            addresses: addresses.iter().map(|a| a.to_string()).collect(),
            pod_cidrs: vec!["10.42.0.0/24".into()],
            ..Node::default()
        };
        if let Some(zone) = zone {
            n.labels.insert(ZONE_LABEL.into(), zone.into());
            if zone != "worker" {
                n.taints.push(crate::kube::cluster::Taint {
                    key: ZONE_TAINT_KEY.into(),
                    value: Some(zone.into()),
                    effect: "NoExecute".into(),
                });
            }
        }
        n
    }

    fn core() -> Vec<Node> {
        vec![
            node("cp-1", &["2.31.0.145", "cp-1"], None, true),
            node(
                "ingress-1",
                &["188.245.20.249", "2a01:4f8::1"],
                Some("ingress"),
                false,
            ),
            node("worker-1", &["116.203.18.39"], Some("worker"), false),
            node("workspace-1", &["46.224.235.184"], Some("workspace"), false),
        ]
    }

    #[test]
    fn the_policy_denies_everything_in_and_the_cluster_out() {
        let p = network_policy(&core(), &edge_ports(None));
        assert_eq!(p["metadata"]["name"], POLICY);
        assert_eq!(p["metadata"]["namespace"], NAMESPACE);
        assert_eq!(p["spec"]["podSelector"], json!({}));
        assert_eq!(p["spec"]["policyTypes"], json!(["Ingress", "Egress"]));
        // Nothing comes in.
        assert!(p["spec"].get("ingress").is_none());
        let egress = p["spec"]["egress"].as_array().unwrap();

        // DNS to CoreDNS only.
        assert_eq!(
            egress[0]["to"][0]["podSelector"]["matchLabels"]["k8s-app"],
            "kube-dns"
        );
        assert_eq!(egress[0]["ports"].as_array().unwrap().len(), 2);

        // The internet, without the cluster, the metadata address or a node.
        let internet = &egress[1]["to"];
        assert_eq!(
            internet.as_array().unwrap().len(),
            1,
            "single stack: no ::/0"
        );
        assert_eq!(internet[0]["ipBlock"]["cidr"], "0.0.0.0/0");
        let except: Vec<&str> = internet[0]["ipBlock"]["except"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c.as_str().unwrap())
            .collect();
        for c in [
            "10.0.0.0/8",
            "169.254.0.0/16",
            "172.16.0.0/12",
            "192.168.0.0/16",
            "2.31.0.145/32",
            "188.245.20.249/32",
            "116.203.18.39/32",
            "46.224.235.184/32",
        ] {
            assert!(except.contains(&c), "{c} is not excepted: {except:?}");
        }
        assert!(egress[1].get("ports").is_none());

        // The Envoys on their own ports, and the ingress nodes on the public
        // ones: nothing else of the nodes.
        let envoys = &egress[2];
        assert_eq!(
            envoys["to"][0]["podSelector"]["matchLabels"][OWNING_CLASS],
            "usecode"
        );
        assert_eq!(
            envoys["ports"],
            json!([{"protocol": "TCP", "port": 10080}, {"protocol": "TCP", "port": 10443}])
        );
        assert_eq!(
            egress[3]["to"],
            json!([{"ipBlock": {"cidr": "188.245.20.249/32"}}])
        );
        assert_eq!(
            egress[3]["ports"],
            json!([{"protocol": "TCP", "port": 80}, {"protocol": "TCP", "port": 443}])
        );
        assert_eq!(egress.len(), 4);
    }

    #[test]
    fn the_policy_follows_the_cluster() {
        // git over SSH on the edge.
        let p = network_policy(&core(), &edge_ports(Some(2222)));
        assert_eq!(p["spec"]["egress"][2]["ports"][2]["port"], 2222);
        assert_eq!(p["spec"]["egress"][3]["ports"][2]["port"], 2222);

        // Dual stack: the IPv6 internet too, without the nodes' addresses.
        let mut nodes = core();
        nodes[1].pod_cidrs.push("fd42::/64".into());
        let p = network_policy(&nodes, &edge_ports(None));
        let v6 = &p["spec"]["egress"][1]["to"][1]["ipBlock"];
        assert_eq!(v6["cidr"], "::/0");
        let except = v6["except"].as_array().unwrap();
        assert!(except.contains(&json!("fc00::/7")));
        assert!(except.contains(&json!("2a01:4f8::1/128")));

        // No ingress zone: the edge is on the workers, not on a zone's nodes.
        let nodes: Vec<Node> = core().into_iter().filter(|n| !n.ingress()).collect();
        let p = network_policy(&nodes, &edge_ports(None));
        assert_eq!(
            p["spec"]["egress"][3]["to"],
            json!([{"ipBlock": {"cidr": "116.203.18.39/32"}}])
        );
    }

    #[test]
    fn new_keys_restart_the_pod() {
        let a = manifests(&spec(), "ssh-ed25519 A\n");
        let b = manifests(&spec(), "ssh-ed25519 B\n");
        let fp = |m: &[Value]| m[1]["spec"]["template"]["metadata"]["annotations"].clone();
        assert_ne!(fp(&a), fp(&b));
    }

    #[test]
    fn reads_the_public_keys() {
        let dir = std::env::temp_dir().join(format!("uc-ws-keys-{}", std::process::id()));
        std::fs::create_dir_all(dir.join(".ssh")).unwrap();
        assert!(authorized_keys(&dir, &[]).is_err());
        std::fs::write(dir.join(".ssh/id_ed25519.pub"), "ssh-ed25519 AAAA ada\n\n").unwrap();
        std::fs::write(dir.join(".ssh/id_ed25519"), "private").unwrap();
        std::fs::write(dir.join(".ssh/._id_ed25519.pub"), [0u8, 5, 22, 7, 0xff]).unwrap();
        assert_eq!(
            authorized_keys(&dir, &[]).unwrap(),
            "ssh-ed25519 AAAA ada\n"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn users() {
        for good in ["hg", "evgnomon", "_ci", "a-b_1"] {
            assert!(check_user(good).is_ok(), "{good}");
        }
        for bad in ["", "root", "Hamed", "1a", "a.b", "-a", &"a".repeat(33)] {
            assert!(check_user(bad).is_err(), "{bad}");
        }
        let user = local_user(&std::env::temp_dir(), Some("hg".into())).unwrap();
        assert_eq!(user.name, "hg");
        assert!(local_user(&std::env::temp_dir(), Some("root".into())).is_err());
    }

    #[test]
    fn quotes_for_the_proxy_command() {
        assert_eq!(
            proxy_command("/usr/local/bin/uc-workspace", "cp-1", "ada"),
            "/usr/local/bin/uc-workspace proxy --context cp-1 ada"
        );
        assert_eq!(sh_quote("my ctx"), "'my ctx'");
        assert_eq!(sh_quote("it's"), r"'it'\''s'");
        let entry = ssh_config("ada", "hg", "uc-workspace proxy --context cp-1 ada");
        assert!(entry.starts_with("Host ada uc-ws-ada\n  HostName uc-ws-ada\n  User hg\n"));
        let text = settings("ada", "hg", "cp-1", "p");
        assert!(text.contains("ssh-remote+ada /home/hg"));
        assert_eq!(
            ssh_config_path(Path::new("/h"), "ada"),
            Path::new("/h/.ssh/config.d/uc-ws-ada.conf")
        );
        assert!(includes_config_d("# x\nInclude config.d/*\n"));
        assert!(includes_config_d("include ~/.ssh/config.d/*.conf"));
        assert!(!includes_config_d("Host a\n  HostName config.d/\n"));
    }

    #[test]
    fn lists_the_workspaces() {
        let list = json!({"items": [
            {"metadata": {"labels": {LABEL: "bob"}}, "spec": {"replicas": 0,
              "template": {"spec": {"containers": [{"image": "i"}]}}}, "status": {}},
            {"metadata": {"labels": {LABEL: "ada"}}, "spec": {"replicas": 1,
              "template": {"spec": {"containers": [{"image": "i"}]}}}, "status": {"readyReplicas": 1}},
            {"metadata": {"labels": {}}, "spec": {}},
        ]});
        let r = rows(&list);
        assert_eq!(r.len(), 2);
        assert_eq!(
            (r[0].name.as_str(), r[0].state.as_str()),
            ("ada", "running")
        );
        assert_eq!(r[1].state, "stopped");
    }
}
