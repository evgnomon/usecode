// License-Identifier: HGL
// Copyright (C) The Usecode Authors (see AUTHORS)

//! `envoy_gateway`: the cluster's edge, [Envoy Gateway](https://gateway.envoyproxy.io)
//! (`oci://docker.io/envoyproxy/gateway-helm`), in place of k3s's Traefik
//! (ADR-0001).
//!
//! Traefik is controller and proxy in one, so the pod on the edge holds an
//! API token that reads Secrets. Here the two are apart: the controller runs
//! on the controllers (the `system` zone), and the Envoy proxies get their
//! config from it over xDS, with no Kubernetes permissions and no token the
//! API server takes (theirs is for the controller's audience only).
//!
//! What the role sets up:
//!
//! * The pinned chart in `envoy-gateway-system`, which is labelled
//!   `usecode.dev/zone=ingress` so the proxies may tolerate the ingress
//!   zone's taint. Its own CRDs follow the chart on every run; the Gateway
//!   API CRDs it brings (the experimental channel, with `TCPRoute`,
//!   `UDPRoute` and `TLSRoute`) only go in where the cluster has none of its
//!   own, so the ones k3s's Traefik installed stay as they are.
//! * One `GatewayClass`, `usecode`, whose `EnvoyProxy` merges every role's
//!   Gateway onto one fleet of Envoys behind one `LoadBalancer`, with
//!   `externalTrafficPolicy: Local` so the backends see who connected. The
//!   Envoys run on every ingress node when the cluster has an ingress zone,
//!   else on every worker, as Traefik does.
//! * The `edge` Gateway: port 80 for every name. The roles put their
//!   HTTP-to-HTTPS redirects on it, and cert-manager its HTTP-01 answers.
//!   Each role brings its own Gateway for 443 (see [`Site`]), so its
//!   certificate stays in its own namespace.
//! * The `letsencrypt` ClusterIssuer, answering HTTP-01 through the edge,
//!   once cert-manager is there (`lib/infra/k8s/cert-manager/install.sh`,
//!   which turns its Gateway API support on).
//!
//! Ports that aren't HTTP (mail, DNS, git over SSH) are a [`Passthrough`]:
//! a role's own Gateway with TCP and UDP listeners, and routes that pass
//! the bytes through, with the PROXY protocol where the backend wants the
//! client's address. Once the edge is Envoy's alone, every backend's
//! namespace takes connections only from the Envoys ([`edge_only`]).
//!
//! While Traefik still runs, its ServiceLB pods hold ports 80 and 443, so
//! Envoy stays inert: the roles keep their Ingresses for Traefik next to
//! their Gateways, and the issuer keeps answering through Traefik. Once
//! Traefik is off (`uc kube traefik off`, on every controller), Envoy takes
//! the ports, and the next `uc kube sync` deletes what the roles left for
//! Traefik ([`forget_traefik`]), moves the issuer over, and moves mail and
//! DNS from their own `LoadBalancer`s onto the edge ([`release_lb`]).
//!
//! Variables (`-e` or the user config):
//!
//! * `envoy_gateway_version`: the chart version (default: the one this role
//!   was written against).

use crate::configure::ctx::Ctx;
use crate::configure::engine::{Outcome, Plan, Task};
use crate::configure::modules::copy;
use crate::configure::vars::Vars;
use crate::kube::cluster::{
    CONTROL_PLANE, Cluster, TRAEFIK_CLASS, ZONE_INGRESS, ZONE_LABEL, ZONE_TAINT_KEY,
};
use crate::kube::{apply, files_dir, get_json, helm, kubectl, var};
use anyhow::{Context, Result, bail};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::net::IpAddr;
use std::path::Path;
use std::sync::Arc;

pub const NAMESPACE: &str = "envoy-gateway-system";
const RELEASE: &str = "envoy-gateway";
const CHART: &str = "oci://docker.io/envoyproxy/gateway-helm";
/// The chart version this role was written against. It brings Gateway API
/// v1.6.1.
const CHART_VERSION: &str = "v1.10.0";
const CONTROLLER: &str = "gateway.envoyproxy.io/gatewayclass-controller";
/// The GatewayClass every role's Gateway is in, and its EnvoyProxy.
pub const CLASS: &str = "usecode";
/// The Gateway that takes port 80.
pub const EDGE: &str = "edge";
/// Its one listener.
pub const EDGE_HTTP: &str = "http";
/// The ClusterIssuer every role's certificate comes from.
pub const ISSUER: &str = "letsencrypt";
/// The label EG puts on the Envoys and their Service.
pub const OWNING_CLASS: &str = "gateway.envoyproxy.io/owning-gatewayclass";
/// The labels ServiceLB puts on the pods that publish a `LoadBalancer`.
const LB_SERVICE: &str = "svccontroller.k3s.cattle.io/svcname";
const LB_NAMESPACE: &str = "svccontroller.k3s.cattle.io/svcnamespace";
/// ServiceLB (k3s's `LoadBalancer`) only runs on nodes with this label
/// once any node has it: `uc kube enable --zone ingress` gives it the
/// ingress nodes.
pub const ENABLE_LB: &str = "svccontroller.k3s.cattle.io/enablelb";
/// The tolerations ServiceLB's pods get for a Service.
const LB_TOLERATIONS: &str = "svccontroller.k3s.cattle.io/tolerations";
/// The taint hardened controllers carry, which `system` pods tolerate.
const CRITICAL_ADDONS: &str = "CriticalAddonsOnly";
/// The audiences the k3s API server takes tokens for.
const API_AUDIENCES: [&str; 2] = ["https://kubernetes.default.svc.cluster.local", "k3s"];
/// The task the roles' Gateways wait for: the class and the edge exist.
pub const READY: &str = "envoy_gateway/edge";

/// What the user decided, from the variables, and what the cluster is.
#[derive(Debug, Clone, Default)]
pub struct Settings {
    pub version: String,
    /// The ingress nodes, where the Envoys run; none means the workers.
    pub ingress_nodes: Vec<String>,
    /// k3s's Traefik still runs.
    pub traefik: bool,
}

impl Settings {
    pub fn load(vars: &Vars, cluster: &Cluster) -> Result<Settings> {
        Ok(Settings {
            version: var(vars, "envoy_gateway_version")?.unwrap_or_else(|| CHART_VERSION.into()),
            ingress_nodes: cluster
                .ingress_nodes()
                .iter()
                .map(|n| n.name.clone())
                .collect(),
            traefik: cluster.traefik(),
        })
    }

    fn zoned(&self) -> bool {
        !self.ingress_nodes.is_empty()
    }

    /// The chart values: the controller on the controllers.
    pub fn values(&self) -> Value {
        json!({
            "deployment": {"pod": {
                "nodeSelector": {CONTROL_PLANE: "true"},
                "tolerations": [{"key": CRITICAL_ADDONS, "operator": "Exists"}],
            }},
        })
    }

    /// The namespace, the EnvoyProxy, the GatewayClass and the edge.
    pub fn manifest(&self) -> Value {
        let ingress_toleration = json!({
            "key": ZONE_TAINT_KEY,
            "operator": "Equal",
            "value": ZONE_INGRESS,
            "effect": "NoExecute",
        });
        let (placement, tolerations) = if self.zoned() {
            (
                json!({"key": ZONE_LABEL, "operator": "In", "values": [ZONE_INGRESS]}),
                json!([ingress_toleration]),
            )
        } else {
            (
                json!({"key": CONTROL_PLANE, "operator": "DoesNotExist"}),
                json!([]),
            )
        };
        let mut service = json!({
            "type": "LoadBalancer",
            // Keeps the clients' addresses; every node ServiceLB answers on
            // runs an Envoy, so none drops what it takes.
            "externalTrafficPolicy": "Local",
        });
        if self.zoned() {
            // ServiceLB's pods run in kube-system, which may tolerate it.
            service["annotations"] =
                json!({LB_TOLERATIONS: json!([ingress_toleration]).to_string()});
        }
        let proxy = json!({
            "apiVersion": "gateway.envoyproxy.io/v1alpha1",
            "kind": "EnvoyProxy",
            "metadata": {"name": CLASS, "namespace": NAMESPACE},
            "spec": {
                // One fleet and one LoadBalancer for every role's Gateway.
                "mergeGateways": true,
                "provider": {"type": "Kubernetes", "kubernetes": {
                    "envoyDaemonSet": {
                        "pod": {
                            "affinity": {"nodeAffinity": {"requiredDuringSchedulingIgnoredDuringExecution": {
                                "nodeSelectorTerms": [{"matchExpressions": [placement]}],
                            }}},
                            "tolerations": tolerations,
                        },
                        "container": {"resources": {
                            "requests": {"cpu": "50m", "memory": "64Mi"},
                            "limits": {"memory": "512Mi"},
                        }},
                    },
                    "envoyService": service,
                }},
            },
        });
        let class = json!({
            "apiVersion": "gateway.networking.k8s.io/v1",
            "kind": "GatewayClass",
            "metadata": {"name": CLASS},
            "spec": {
                "controllerName": CONTROLLER,
                "parametersRef": {
                    "group": "gateway.envoyproxy.io",
                    "kind": "EnvoyProxy",
                    "name": CLASS,
                    "namespace": NAMESPACE,
                },
            },
        });
        let edge = json!({
            "apiVersion": "gateway.networking.k8s.io/v1",
            "kind": "Gateway",
            "metadata": {"name": EDGE, "namespace": NAMESPACE},
            "spec": {
                "gatewayClassName": CLASS,
                "listeners": [{
                    "name": EDGE_HTTP,
                    "port": 80,
                    "protocol": "HTTP",
                    "allowedRoutes": {"namespaces": {"from": "All"}},
                }],
            },
        });
        json!({"apiVersion": "v1", "kind": "List", "items": [proxy, class, edge]})
    }

    /// The `letsencrypt` ClusterIssuer: HTTP-01 through Traefik while it
    /// runs, through the edge after.
    pub fn issuer(&self) -> Value {
        let solver = if self.traefik {
            json!({"ingress": {"ingressClassName": TRAEFIK_CLASS}})
        } else {
            json!({"gatewayHTTPRoute": {"parentRefs": [{
                "kind": "Gateway",
                "name": EDGE,
                "namespace": NAMESPACE,
                "sectionName": EDGE_HTTP,
            }]}})
        };
        json!({
            "apiVersion": "cert-manager.io/v1",
            "kind": "ClusterIssuer",
            "metadata": {"name": ISSUER},
            "spec": {"acme": {
                "server": "https://acme-v02.api.letsencrypt.org/directory",
                "privateKeySecretRef": {"name": "letsencrypt-account-key"},
                "solvers": [{"http01": solver}],
            }},
        })
    }
}

/// The namespace the Envoys run in, labelled into the ingress zone.
fn namespace() -> Value {
    json!({
        "apiVersion": "v1",
        "kind": "Namespace",
        "metadata": {"name": NAMESPACE, "labels": {ZONE_TAINT_KEY: ZONE_INGRESS}},
    })
}

pub fn tasks(plan: &mut Plan, cluster: &Arc<Cluster>, vars: &Vars) -> Result<()> {
    let settings = Arc::new(Settings::load(vars, cluster)?);
    let values_file = files_dir(vars, cluster).join("envoy-gateway-values.yaml");
    let values_yaml = format!(
        "# Written by `uc kube sync -t envoy_gateway` for context {}.\n\
         # It is rewritten on every run: change the variables, not this file.\n{}",
        cluster.context,
        serde_yaml::to_string(&settings.values())?
    );

    let (c, s) = (cluster.clone(), settings.clone());
    plan.add(
        Task::new("envoy_gateway/report", "Plan the edge: where Envoy runs")
            .tags(&["envoy_gateway", "edge"])
            .run(move |ctx| async move { report(&ctx, &c, &s).await }),
    );

    let c = cluster.clone();
    let ns = namespace().to_string();
    plan.add(
        Task::new(
            "envoy_gateway/namespace",
            "Create envoy-gateway-system in the ingress zone",
        )
        .tags(&["envoy_gateway", "edge"])
        .after(["envoy_gateway/report"])
        .run(move |ctx| async move { apply(&ctx, &c, &ns).await }),
    );

    let (c, s) = (cluster.clone(), settings.clone());
    plan.add(
        Task::new(
            "envoy_gateway/crds",
            "Install Envoy Gateway's CRDs, and the Gateway API's where missing",
        )
        .tags(&["envoy_gateway", "edge"])
        .after(["envoy_gateway/report"])
        .run(move |ctx| async move { crds(&ctx, &c, &s).await }),
    );

    let vf = values_file.clone();
    plan.add(
        Task::new("envoy_gateway/files", "Write the chart values")
            .tags(&["envoy_gateway", "edge"])
            .after(["envoy_gateway/report"])
            .run(move |ctx| async move {
                let outcome = copy::content(&ctx, &values_yaml, &vf, Some(0o644), false).await?;
                ctx.log(&vf.display().to_string());
                Ok(outcome)
            }),
    );

    let (c, s, vf) = (cluster.clone(), settings.clone(), values_file);
    plan.add(
        Task::new(
            "envoy_gateway/install",
            "Install Envoy Gateway on the controllers with helm",
        )
        .tags(&["envoy_gateway", "edge"])
        .after([
            "envoy_gateway/namespace",
            "envoy_gateway/crds",
            "envoy_gateway/files",
        ])
        .run(move |ctx| async move { install(&ctx, &c, &s, &vf).await }),
    );

    let (c, manifest) = (cluster.clone(), settings.manifest().to_string());
    plan.add(
        Task::new(
            READY,
            "Make the usecode GatewayClass, its Envoys and the edge on port 80",
        )
        .tags(&["envoy_gateway", "edge"])
        .after(["envoy_gateway/install"])
        .run(move |ctx| async move {
            // Under --check the CRDs may not be there to diff against yet.
            if ctx.check() && ctx.deps_changed() {
                return Ok(Outcome::Changed);
            }
            apply(&ctx, &c, &manifest).await
        }),
    );

    let (c, s) = (cluster.clone(), settings.clone());
    plan.add(
        Task::new(
            "envoy_gateway/issuer",
            "Keep the letsencrypt ClusterIssuer answering through the edge",
        )
        .tags(&["envoy_gateway", "edge"])
        .after([READY])
        .run(move |ctx| async move { issuer(&ctx, &c, &s).await }),
    );

    let (c, s) = (cluster.clone(), settings.clone());
    plan.add(
        Task::new(
            "envoy_gateway/verify",
            "Check the Envoys run where they should, with no API token",
        )
        .tags(&["envoy_gateway", "edge"])
        .after([READY])
        .run(move |ctx| async move { verify(&ctx, &c, &s).await }),
    );
    Ok(())
}

async fn report(ctx: &Ctx, cluster: &Cluster, s: &Settings) -> Result<Outcome> {
    if s.zoned() {
        ctx.note(&format!(
            "Envoy runs on the ingress nodes: {}",
            s.ingress_nodes.join(", ")
        ));
        let unlisted: Vec<&str> = cluster
            .ingress_nodes()
            .into_iter()
            .filter(|n| n.label(ENABLE_LB) != Some("true"))
            .map(|n| n.name.as_str())
            .collect();
        if !unlisted.is_empty() {
            ctx.note(&format!(
                "warning: {} lack {ENABLE_LB}=true, so ServiceLB answers on every node; \
                 `uc kube enable HOST --to CONTROLLER --zone ingress` sets it",
                unlisted.join(", ")
            ));
        }
    } else {
        ctx.note("Envoy runs on every worker: the cluster has no ingress zone");
    }
    if s.traefik {
        ctx.note(
            "k3s's Traefik still holds ports 80 and 443, so Envoy waits behind it and \
             the roles keep their Ingresses; disable Traefik to cut over",
        );
    }

    // cert-manager makes a Gateway's certificates only with its Gateway API
    // support on.
    let mut config = String::new();
    let mut installed = false;
    for what in ["deployment/cert-manager", "configmaps"] {
        let out = kubectl(ctx, cluster)
            .args(["-n", "cert-manager", "get", what, "-o", "json"])
            .any_code()
            .read_only()
            .output()
            .await?;
        installed |= out.success() && what.starts_with("deployment");
        config.push_str(&out.stdout);
    }
    if installed
        && !config.contains("enableGatewayAPI: true")
        && !config.contains("--enable-gateway-api")
    {
        ctx.note(
            "warning: cert-manager has its Gateway API support off, so the roles' \
             Gateways get no certificates; run lib/infra/k8s/cert-manager/install.sh",
        );
    }
    Ok(Outcome::Ok)
}

/// One CRD from the chart.
#[derive(Deserialize)]
struct Crd {
    metadata: CrdMeta,
    spec: CrdSpec,
}

#[derive(Deserialize)]
struct CrdMeta {
    name: String,
}

#[derive(Deserialize)]
struct CrdSpec {
    group: String,
}

/// The chart's CRDs `kubectl apply` gets: Envoy Gateway's own always, the
/// Gateway API's only where the cluster has none (`existing`).
fn wanted_crds(all: &str, existing: &BTreeSet<String>) -> Result<Vec<serde_yaml::Value>> {
    let mut wanted = Vec::new();
    for doc in serde_yaml::Deserializer::from_str(all) {
        let value = serde_yaml::Value::deserialize(doc)?;
        if value.is_null() {
            continue;
        }
        let crd: Crd = serde_yaml::from_value(value.clone()).context("reading the chart's CRDs")?;
        let ours = crd.spec.group == "gateway.envoyproxy.io";
        if ours || !existing.contains(&crd.metadata.name) {
            wanted.push(value);
        }
    }
    Ok(wanted)
}

async fn crds(ctx: &Ctx, cluster: &Cluster, s: &Settings) -> Result<Outcome> {
    let shown = ctx
        .cmd("helm")
        .args(["show", "crds", CHART, "--version", &s.version])
        .read_only()
        .output()
        .await?;
    let existing = kubectl(ctx, cluster)
        .args(["get", "crd", "-o", "name"])
        .read_only()
        .output()
        .await?;
    let existing: BTreeSet<String> = existing
        .stdout
        .lines()
        .filter_map(|l| {
            l.trim()
                .strip_prefix("customresourcedefinition.apiextensions.k8s.io/")
        })
        .map(str::to_string)
        .collect();
    let wanted = wanted_crds(&shown.stdout, &existing)?;
    let list = json!({
        "apiVersion": "v1",
        "kind": "List",
        "items": serde_json::to_value(&wanted)?,
    })
    .to_string();
    // Server-side: the CRDs are too big for the last-applied annotation,
    // and server-side apply says "serverside-applied" changed or not.
    let diff = kubectl(ctx, cluster)
        .args(["diff", "--server-side", "--force-conflicts", "-f", "-"])
        .stdin(list.clone())
        .ok_codes(&[0, 1])
        .read_only()
        .output()
        .await?;
    if diff.code == 0 {
        return Ok(Outcome::Ok);
    }
    kubectl(ctx, cluster)
        .args(["apply", "--server-side", "--force-conflicts", "-f", "-"])
        .stdin(list)
        .run_step()
        .await
}

async fn install(
    ctx: &Ctx,
    cluster: &Cluster,
    s: &Settings,
    values_file: &Path,
) -> Result<Outcome> {
    let list = helm(ctx, cluster)
        .args([
            "list",
            "-n",
            NAMESPACE,
            "--filter",
            &format!("^{RELEASE}$"),
            "-o",
            "json",
        ])
        .read_only()
        .output()
        .await?;
    let releases: Vec<Value> = serde_json::from_str(&list.stdout)?;
    let deployed = releases.first().is_some_and(|r| {
        r["status"] == "deployed" && r["chart"] == format!("gateway-helm-{}", s.version)
    });
    if deployed {
        let got = helm(ctx, cluster)
            .args(["get", "values", RELEASE, "-n", NAMESPACE, "-o", "json"])
            .read_only()
            .output()
            .await?;
        let got: Value = serde_json::from_str(&got.stdout)?;
        if got == s.values() {
            return Ok(Outcome::Ok);
        }
    }
    if ctx.check() {
        return Ok(Outcome::Changed);
    }
    let installed = helm(ctx, cluster)
        .args(["upgrade", "--install", RELEASE, CHART, "-n", NAMESPACE])
        .args(["--version", &s.version])
        // envoy_gateway/crds sees to them.
        .arg("--skip-crds")
        .arg("-f")
        .arg(values_file.display().to_string())
        .args(["--wait", "--timeout", "5m"])
        .output()
        .await;
    if let Err(err) = installed {
        bail!("{err:#}\n\n{}", logs(ctx, cluster).await);
    }
    Ok(Outcome::Changed)
}

async fn issuer(ctx: &Ctx, cluster: &Cluster, s: &Settings) -> Result<Outcome> {
    let crd = kubectl(ctx, cluster)
        .args(["get", "crd", "clusterissuers.cert-manager.io", "-o", "name"])
        .any_code()
        .read_only()
        .output()
        .await?;
    if !crd.success() {
        return Ok(Outcome::Skipped(
            "cert-manager is not installed: lib/infra/k8s/cert-manager/install.sh".into(),
        ));
    }
    let outcome = apply(ctx, cluster, &s.issuer().to_string()).await?;
    if s.traefik {
        ctx.log("HTTP-01 answers go through Traefik until it is off");
    } else {
        ctx.log(&format!("HTTP-01 answers go through {NAMESPACE}/{EDGE}"));
    }
    Ok(outcome)
}

async fn verify(ctx: &Ctx, cluster: &Cluster, s: &Settings) -> Result<Outcome> {
    if ctx.check() && ctx.deps_changed() {
        return Ok(Outcome::Skipped("checked once it is installed".into()));
    }
    let mut problems = Vec::new();

    let class = get_json(ctx, cluster, &["get", "gatewayclass", CLASS]).await?;
    if !condition(&class, "Accepted") {
        problems.push(format!(
            "the GatewayClass {CLASS} is not accepted: {}",
            message(&class, "Accepted")
        ));
    }

    let selector = envoys();
    // The controller makes the Envoys a little after the class is accepted.
    let mut pods = Vec::new();
    for _ in 0..30 {
        let got = get_json(
            ctx,
            cluster,
            &["-n", NAMESPACE, "get", "pods", "-l", &selector],
        )
        .await?;
        pods = got["items"].as_array().cloned().unwrap_or_default();
        if !pods.is_empty() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_secs(4)).await;
    }
    if !pods.is_empty() {
        let ready = kubectl(ctx, cluster)
            .args(["-n", NAMESPACE, "wait", "pod", "-l", &selector])
            .args(["--for=condition=Ready", "--timeout=300s"])
            .any_code()
            .read_only()
            .output()
            .await?;
        if !ready.success() {
            problems.push(format!(
                "the Envoys are not ready: {}",
                ready.combined().trim()
            ));
        }
    }
    if pods.is_empty() {
        problems.push(format!("no Envoy runs yet (pods with {selector})"));
    }
    for pod in &pods {
        let name = pod["metadata"]["name"].as_str().unwrap_or("?");
        let node = pod["spec"]["nodeName"].as_str().unwrap_or_default();
        if s.zoned() && !node.is_empty() && !s.ingress_nodes.iter().any(|n| n == node) {
            problems.push(format!("{name} runs on {node}, outside the ingress zone"));
        }
        problems.extend(token_problems(pod));
    }

    let services = get_json(
        ctx,
        cluster,
        &["-n", NAMESPACE, "get", "services", "-l", &selector],
    )
    .await?;
    let answers: Vec<String> = answers(&services).iter().map(IpAddr::to_string).collect();
    if answers.is_empty() {
        if s.traefik {
            ctx.note("Envoy has no address yet: Traefik holds ports 80 and 443");
        } else {
            problems.push("the Envoys' LoadBalancer has no address yet".into());
        }
    } else {
        ctx.log(&format!("the edge answers on {}", answers.join(", ")));
    }

    if !problems.is_empty() {
        bail!("{}\n\n{}", problems.join("\n"), logs(ctx, cluster).await);
    }
    Ok(Outcome::Ok)
}

/// What is wrong with an Envoy pod's credentials: it must get no service
/// account token, and the token it uses for xDS must not be for the API
/// server.
fn token_problems(pod: &Value) -> Vec<String> {
    let name = pod["metadata"]["name"].as_str().unwrap_or("?");
    let mut problems = Vec::new();
    if pod["spec"]["automountServiceAccountToken"] != json!(false) {
        problems.push(format!("{name} mounts a service account token"));
    }
    let tokens = pod["spec"]["volumes"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|v| {
            v["projected"]["sources"]
                .as_array()
                .cloned()
                .unwrap_or_default()
        })
        .filter(|src| src.get("serviceAccountToken").is_some());
    for src in tokens {
        let audience = src["serviceAccountToken"]["audience"]
            .as_str()
            .unwrap_or_default();
        if audience.is_empty() || API_AUDIENCES.contains(&audience) {
            problems.push(format!(
                "{name} has a token the API server takes (audience {:?})",
                if audience.is_empty() {
                    "the API server's"
                } else {
                    audience
                }
            ));
        }
    }
    problems
}

fn condition(obj: &Value, kind: &str) -> bool {
    obj["status"]["conditions"]
        .as_array()
        .into_iter()
        .flatten()
        .any(|c| c["type"] == kind && c["status"] == "True")
}

fn message(obj: &Value, kind: &str) -> String {
    obj["status"]["conditions"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|c| c["type"] == kind)
        .and_then(|c| c["message"].as_str())
        .unwrap_or("no status yet")
        .to_string()
}

/// The tail of the controller's logs, for a failure message.
async fn logs(ctx: &Ctx, cluster: &Cluster) -> String {
    let args = ["logs", "deployment/envoy-gateway", "--tail=30"];
    match kubectl(ctx, cluster)
        .args(["-n", NAMESPACE])
        .args(args)
        .any_code()
        .read_only()
        .output()
        .await
    {
        Ok(out) => format!(
            "kubectl {}:\n{}\n",
            args.join(" "),
            out.combined().trim_end()
        ),
        Err(_) => String::new(),
    }
}

/// What a role puts on the edge for a name it serves over HTTPS: its own
/// Gateway with one HTTPS listener for `host` (cert-manager makes the
/// certificate in `tls_secret`), an HTTPRoute from it to
/// `service:port`, and a route on the edge's port 80 that sends plain HTTP
/// to HTTPS.
#[derive(Debug, Clone, Copy)]
pub struct Site<'a> {
    pub namespace: &'a str,
    /// The Gateway's and the routes' name.
    pub name: &'a str,
    pub host: &'a str,
    pub tls_secret: &'a str,
    pub service: &'a str,
    pub port: u16,
}

impl Site<'_> {
    /// The Gateway and its routes.
    pub fn objects(&self) -> Vec<Value> {
        let meta = |name: &str| json!({"name": name, "namespace": self.namespace});
        let gateway = json!({
            "apiVersion": "gateway.networking.k8s.io/v1",
            "kind": "Gateway",
            "metadata": {
                "name": self.name,
                "namespace": self.namespace,
                "annotations": {"cert-manager.io/cluster-issuer": ISSUER},
            },
            "spec": {
                "gatewayClassName": CLASS,
                "listeners": [{
                    "name": "https",
                    "port": 443,
                    "protocol": "HTTPS",
                    "hostname": self.host,
                    "tls": {
                        "mode": "Terminate",
                        "certificateRefs": [{"kind": "Secret", "name": self.tls_secret}],
                    },
                    "allowedRoutes": {"namespaces": {"from": "Same"}},
                }],
            },
        });
        let route = json!({
            "apiVersion": "gateway.networking.k8s.io/v1",
            "kind": "HTTPRoute",
            "metadata": meta(self.name),
            "spec": {
                "parentRefs": [{"name": self.name, "sectionName": "https"}],
                "hostnames": [self.host],
                "rules": [{
                    "backendRefs": [{"name": self.service, "port": self.port}],
                    // No limit on a request, as with Traefik: a git push or
                    // an upload is one long one. Envoy still drops an idle one.
                    "timeouts": {"request": "0s"},
                }],
            },
        });
        vec![
            gateway,
            route,
            redirect(self.namespace, self.name, self.host),
        ]
    }

    /// The Ingress Traefik serves the name with until it is off. Its
    /// certificate is the Gateway's too: cert-manager keeps the Ingress's
    /// and leaves the Gateway's alone while both are there.
    pub fn traefik_ingress(&self) -> Value {
        json!({
            "apiVersion": "networking.k8s.io/v1",
            "kind": "Ingress",
            "metadata": {
                "name": self.name,
                "namespace": self.namespace,
                "annotations": {
                    "cert-manager.io/cluster-issuer": ISSUER,
                    "traefik.ingress.kubernetes.io/router.middlewares":
                        format!("{}-{TRAEFIK_REDIRECT}@kubernetescrd", self.namespace),
                },
            },
            "spec": {
                "ingressClassName": TRAEFIK_CLASS,
                "tls": [{"hosts": [self.host], "secretName": self.tls_secret}],
                "rules": [{"host": self.host, "http": {"paths": [{
                    "path": "/",
                    "pathType": "Prefix",
                    "backend": {"service": {"name": self.service, "port": {"number": self.port}}},
                }]}}],
            },
        })
    }
}

/// The route on the edge's port 80 that sends `host` to HTTPS.
pub fn redirect(namespace: &str, name: &str, host: &str) -> Value {
    json!({
        "apiVersion": "gateway.networking.k8s.io/v1",
        "kind": "HTTPRoute",
        "metadata": {"name": format!("{name}-redirect"), "namespace": namespace},
        "spec": {
            "parentRefs": [{"name": EDGE, "namespace": NAMESPACE, "sectionName": EDGE_HTTP}],
            "hostnames": [host],
            "rules": [{"filters": [{
                "type": "RequestRedirect",
                "requestRedirect": {"scheme": "https", "statusCode": 301},
            }]}],
        },
    })
}

/// The label selector of the Envoys and their Service.
pub fn envoys() -> String {
    format!("{OWNING_CLASS}={CLASS}")
}

/// The addresses a `LoadBalancer` Service answers on, or every Service of
/// a `List`.
pub fn answers(services: &Value) -> Vec<IpAddr> {
    let one = std::slice::from_ref(services);
    let all = services["items"].as_array().map_or(one, Vec::as_slice);
    let mut ips: Vec<IpAddr> = all
        .iter()
        .flat_map(|svc| {
            svc["status"]["loadBalancer"]["ingress"]
                .as_array()
                .cloned()
                .unwrap_or_default()
        })
        .filter_map(|i| i["ip"].as_str()?.parse().ok())
        .collect();
    ips.sort();
    ips.dedup();
    ips
}

/// Where the edge answers: the addresses of the Envoys' `LoadBalancer`.
pub async fn edge_addresses(ctx: &Ctx, cluster: &Cluster) -> Result<Vec<IpAddr>> {
    let services = get_json(
        ctx,
        cluster,
        &["-n", NAMESPACE, "get", "services", "-l", &envoys()],
    )
    .await?;
    Ok(answers(&services))
}

/// One port a [`Passthrough`] takes.
#[derive(Debug, Clone, Copy)]
pub struct Port<'a> {
    /// The listener's name, and its route's after the Gateway's.
    pub name: &'a str,
    /// The port the edge answers on, and the backend Service's.
    pub port: u16,
    pub udp: bool,
}

/// What a role puts on the edge for ports that aren't HTTP: mail, DNS,
/// git over SSH. A Gateway of its own with a TCP or UDP listener for each
/// port, and a `TCPRoute` or `UDPRoute` from it to the same port of
/// `service`. Envoy passes the bytes through as they are, so TLS (mail's
/// implicit and STARTTLS alike) ends at the backend, and no key of it sits
/// in the ingress zone. With `proxy_protocol`, Envoy opens every TCP
/// connection with a PROXY protocol v2 header, so the backend still sees
/// who connected; the backend has to expect it.
#[derive(Debug, Clone, Copy)]
pub struct Passthrough<'a> {
    pub namespace: &'a str,
    /// The Gateway's name.
    pub name: &'a str,
    pub service: &'a str,
    pub ports: &'a [Port<'a>],
    pub proxy_protocol: bool,
}

impl Passthrough<'_> {
    pub fn route_name(&self, port: &Port) -> String {
        format!("{}-{}", self.name, port.name)
    }

    /// The Gateway, its routes, and the policy that turns the PROXY
    /// protocol on.
    pub fn objects(&self) -> Vec<Value> {
        let kind = |p: &Port| if p.udp { "UDPRoute" } else { "TCPRoute" };
        let listeners: Vec<Value> = self
            .ports
            .iter()
            .map(|p| {
                json!({
                    "name": p.name,
                    "port": p.port,
                    "protocol": if p.udp { "UDP" } else { "TCP" },
                    "allowedRoutes": {
                        "namespaces": {"from": "Same"},
                        "kinds": [{"kind": kind(p)}],
                    },
                })
            })
            .collect();
        let mut objects = vec![json!({
            "apiVersion": "gateway.networking.k8s.io/v1",
            "kind": "Gateway",
            "metadata": {"name": self.name, "namespace": self.namespace},
            "spec": {"gatewayClassName": CLASS, "listeners": listeners},
        })];
        objects.extend(self.ports.iter().map(|p| {
            json!({
                "apiVersion": "gateway.networking.k8s.io/v1",
                "kind": kind(p),
                "metadata": {"name": self.route_name(p), "namespace": self.namespace},
                "spec": {
                    "parentRefs": [{"name": self.name, "sectionName": p.name}],
                    "rules": [{"backendRefs": [{"name": self.service, "port": p.port}]}],
                },
            })
        }));
        let tcp: Vec<Value> = self
            .ports
            .iter()
            .filter(|p| !p.udp)
            .map(|p| {
                json!({
                    "group": "gateway.networking.k8s.io",
                    "kind": "TCPRoute",
                    "name": self.route_name(p),
                })
            })
            .collect();
        if self.proxy_protocol && !tcp.is_empty() {
            objects.push(json!({
                "apiVersion": "gateway.envoyproxy.io/v1alpha1",
                "kind": "BackendTrafficPolicy",
                "metadata": {
                    "name": format!("{}-proxy-protocol", self.name),
                    "namespace": self.namespace,
                },
                "spec": {"targetRefs": tcp, "proxyProtocol": {"version": "V2"}},
            }));
        }
        objects
    }
}

/// The NetworkPolicy that keeps a backend's namespace to connections
/// from the Envoys, its own pods, and the namespaces in `also` (ADR-0001:
/// the backends take nothing straight from the internet, or from the
/// rest of the cluster). The kubelet's probes come from the node, which
/// k3s's policies always let in.
pub fn edge_only(namespace: &str, also: &[&str]) -> Value {
    let mut from = vec![
        json!({
            "namespaceSelector": {"matchLabels": {"kubernetes.io/metadata.name": NAMESPACE}},
            "podSelector": {"matchLabels": {OWNING_CLASS: CLASS}},
        }),
        json!({"podSelector": {}}),
    ];
    from.extend(also.iter().map(
        |ns| json!({"namespaceSelector": {"matchLabels": {"kubernetes.io/metadata.name": ns}}}),
    ));
    json!({
        "apiVersion": "networking.k8s.io/v1",
        "kind": "NetworkPolicy",
        "metadata": {"name": EDGE_ONLY, "namespace": namespace},
        "spec": {
            "podSelector": {},
            "policyTypes": ["Ingress"],
            "ingress": [{"from": from}],
        },
    })
}

/// [`edge_only`]'s name.
pub const EDGE_ONLY: &str = "from-the-edge";

/// Adds [`edge_only`] to the kubectl `List` `manifest` once the edge is
/// Envoy's alone: while Traefik runs, its pods and ServiceLB's reach the
/// backends from kube-system.
pub fn guarded(mut manifest: Value, cluster: &Cluster, namespace: &str, also: &[&str]) -> Value {
    if cluster.traefik() {
        return manifest;
    }
    if let Some(items) = manifest["items"].as_array_mut() {
        items.push(edge_only(namespace, also));
    }
    manifest
}

/// Takes `namespace/service` off ServiceLB when it is still a
/// `LoadBalancer`, so its ports are free for the Envoys' own: ServiceLB's
/// pods hold them on the nodes, and while they do the Envoys' can't start
/// there, for any port. A role moving its ports onto the edge calls it
/// before it applies its Gateway.
pub async fn release_lb(
    ctx: &Ctx,
    cluster: &Cluster,
    namespace: &str,
    service: &str,
) -> Result<Outcome> {
    let found = kubectl(ctx, cluster)
        .args(["-n", namespace, "get", "service", service])
        .args(["-o", "jsonpath={.spec.type}"])
        .any_code()
        .read_only()
        .output()
        .await?;
    if !found.success() || found.stdout.trim() != "LoadBalancer" {
        return Ok(Outcome::Ok);
    }
    ctx.log(&format!(
        "{namespace}/{service} leaves ServiceLB for the edge"
    ));
    if ctx.check() {
        return Ok(Outcome::Changed);
    }
    kubectl(ctx, cluster)
        .args(["-n", namespace, "delete", "service", service, "--wait"])
        .output()
        .await?;
    // None left is fine too: kubectl says so with an error.
    kubectl(ctx, cluster)
        .args(["-n", "kube-system", "wait", "--for=delete", "pod"])
        .arg("-l")
        .arg(format!("{LB_SERVICE}={service},{LB_NAMESPACE}={namespace}"))
        .arg("--timeout=180s")
        .any_code()
        .output()
        .await?;
    Ok(Outcome::Changed)
}

/// The Traefik Middleware the roles' Ingresses redirect to HTTPS with.
pub const TRAEFIK_REDIRECT: &str = "redirect-https";

/// That Middleware, in `namespace`.
pub fn traefik_redirect(namespace: &str) -> Value {
    json!({
        "apiVersion": "traefik.io/v1alpha1",
        "kind": "Middleware",
        "metadata": {"name": TRAEFIK_REDIRECT, "namespace": namespace},
        "spec": {"redirectScheme": {"scheme": "https", "permanent": true}},
    })
}

/// Adds the Ingresses Traefik serves `sites` with to the kubectl `List`
/// `manifest`, and their redirect, while Traefik runs.
pub fn with_traefik(mut manifest: Value, cluster: &Cluster, sites: &[Site]) -> Value {
    if !cluster.traefik() || sites.is_empty() {
        return manifest;
    }
    if let Some(items) = manifest["items"].as_array_mut() {
        items.push(traefik_redirect(sites[0].namespace));
        items.extend(sites.iter().map(Site::traefik_ingress));
    }
    manifest
}

/// What a role made for Traefik, to delete once Traefik is gone.
#[derive(Debug, Clone, Default)]
pub struct Leftovers<'a> {
    pub namespace: &'a str,
    pub ingresses: &'a [&'a str],
    /// Objects of Traefik's own CRDs, as (`kind.traefik.io`, name).
    pub traefik: &'a [(&'a str, &'a str)],
    /// The Gateways that take the Ingresses' certificates over.
    pub gateways: &'a [&'a str],
}

/// Deletes what a role left for Traefik, once Traefik is gone. The Ingresses
/// go in the foreground, so the Certificates cert-manager made for them go
/// with them; then the Gateways are touched, so cert-manager makes their
/// Certificates anew, from the secrets that are still there.
pub async fn forget_traefik(ctx: &Ctx, cluster: &Cluster, left: &Leftovers<'_>) -> Result<Outcome> {
    let ns = left.namespace;
    let mut gone = Vec::new();
    let objects = left
        .ingresses
        .iter()
        .map(|i| ("ingress", *i))
        .chain(left.traefik.iter().copied());
    for (kind, name) in objects {
        // A kind whose CRD is gone has nothing left either.
        let found = kubectl(ctx, cluster)
            .args(["-n", ns, "get", kind, name, "-o", "name"])
            .any_code()
            .read_only()
            .output()
            .await?;
        if !found.success() {
            continue;
        }
        gone.push(format!("{kind}/{name}"));
        if ctx.check() {
            continue;
        }
        kubectl(ctx, cluster)
            .args(["-n", ns, "delete", kind, name])
            .args(["--cascade=foreground", "--wait", "--ignore-not-found"])
            .output()
            .await?;
    }
    if gone.is_empty() {
        return Ok(Outcome::Ok);
    }
    ctx.log(&format!(
        "removed what Traefik served in {ns}: {}",
        gone.join(", ")
    ));
    if !ctx.check() && !left.ingresses.is_empty() {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or_default();
        for gateway in left.gateways {
            kubectl(ctx, cluster)
                .args(["-n", ns, "annotate", "gateway", gateway, "--overwrite"])
                .arg(format!("usecode.dev/left-traefik={stamp}"))
                .any_code()
                .output()
                .await?;
        }
    }
    Ok(Outcome::Changed)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings(zoned: bool, traefik: bool) -> Settings {
        Settings {
            version: CHART_VERSION.into(),
            ingress_nodes: if zoned {
                vec!["ingress-1".into()]
            } else {
                vec![]
            },
            traefik,
        }
    }

    fn item<'a>(list: &'a Value, kind: &str) -> &'a Value {
        list["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|i| i["kind"] == kind)
            .unwrap()
    }

    #[test]
    fn the_controller_runs_on_the_controllers() {
        let v = settings(false, false).values();
        assert_eq!(
            v["deployment"]["pod"]["nodeSelector"][CONTROL_PLANE],
            "true"
        );
        assert_eq!(
            v["deployment"]["pod"]["tolerations"][0]["key"],
            CRITICAL_ADDONS
        );
    }

    #[test]
    fn envoy_runs_in_the_ingress_zone_when_there_is_one() {
        let m = settings(true, false).manifest();
        let k8s = &item(&m, "EnvoyProxy")["spec"]["provider"]["kubernetes"];
        let pod = &k8s["envoyDaemonSet"]["pod"];
        assert_eq!(
            pod["affinity"]["nodeAffinity"]["requiredDuringSchedulingIgnoredDuringExecution"]["nodeSelectorTerms"]
                [0]["matchExpressions"][0],
            json!({"key": ZONE_LABEL, "operator": "In", "values": [ZONE_INGRESS]})
        );
        assert_eq!(pod["tolerations"][0]["key"], ZONE_TAINT_KEY);
        assert_eq!(k8s["envoyService"]["externalTrafficPolicy"], "Local");
        let lb: Value = serde_json::from_str(
            k8s["envoyService"]["annotations"][LB_TOLERATIONS]
                .as_str()
                .unwrap(),
        )
        .unwrap();
        assert_eq!(lb[0]["value"], ZONE_INGRESS);
    }

    #[test]
    fn envoy_runs_on_the_workers_without_zones() {
        let m = settings(false, false).manifest();
        let k8s = &item(&m, "EnvoyProxy")["spec"]["provider"]["kubernetes"];
        let pod = &k8s["envoyDaemonSet"]["pod"];
        assert_eq!(
            pod["affinity"]["nodeAffinity"]["requiredDuringSchedulingIgnoredDuringExecution"]["nodeSelectorTerms"]
                [0]["matchExpressions"][0],
            json!({"key": CONTROL_PLANE, "operator": "DoesNotExist"})
        );
        assert_eq!(pod["tolerations"], json!([]));
        assert!(k8s["envoyService"].get("annotations").is_none());
    }

    #[test]
    fn every_gateway_shares_one_fleet() {
        let m = settings(false, false).manifest();
        assert_eq!(item(&m, "EnvoyProxy")["spec"]["mergeGateways"], true);
        let class = item(&m, "GatewayClass");
        assert_eq!(class["spec"]["controllerName"], CONTROLLER);
        assert_eq!(class["spec"]["parametersRef"]["name"], CLASS);
        let edge = item(&m, "Gateway");
        assert_eq!(edge["spec"]["listeners"][0]["port"], 80);
        assert_eq!(
            edge["spec"]["listeners"][0]["allowedRoutes"]["namespaces"]["from"],
            "All"
        );
        assert_eq!(
            namespace()["metadata"]["labels"][ZONE_TAINT_KEY],
            ZONE_INGRESS
        );
    }

    #[test]
    fn the_issuer_answers_where_port_80_is() {
        let with = settings(false, true).issuer();
        let solver = &with["spec"]["acme"]["solvers"][0]["http01"];
        assert_eq!(solver["ingress"]["ingressClassName"], TRAEFIK_CLASS);
        let without = settings(false, false).issuer();
        let solver = &without["spec"]["acme"]["solvers"][0]["http01"];
        assert_eq!(
            solver["gatewayHTTPRoute"]["parentRefs"][0],
            json!({"kind": "Gateway", "name": EDGE, "namespace": NAMESPACE, "sectionName": EDGE_HTTP})
        );
    }

    #[test]
    fn a_site_is_a_gateway_a_route_and_a_redirect() {
        let site = Site {
            namespace: "rustfs",
            name: "rustfs",
            host: "s3.example.com",
            tls_secret: "rustfs-tls",
            service: "rustfs",
            port: 9000,
        };
        let objects = site.objects();
        let gateway = &objects[0];
        assert_eq!(
            gateway["metadata"]["annotations"]["cert-manager.io/cluster-issuer"],
            ISSUER
        );
        let listener = &gateway["spec"]["listeners"][0];
        assert_eq!(listener["hostname"], "s3.example.com");
        assert_eq!(listener["tls"]["certificateRefs"][0]["name"], "rustfs-tls");
        let route = &objects[1];
        assert_eq!(
            route["spec"]["rules"][0]["backendRefs"][0],
            json!({"name": "rustfs", "port": 9000})
        );
        assert_eq!(route["spec"]["rules"][0]["timeouts"]["request"], "0s");
        let redirect = &objects[2];
        assert_eq!(redirect["spec"]["parentRefs"][0]["name"], EDGE);
        assert_eq!(redirect["spec"]["parentRefs"][0]["namespace"], NAMESPACE);
        assert_eq!(
            redirect["spec"]["rules"][0]["filters"][0]["requestRedirect"]["scheme"],
            "https"
        );
        let ingress = site.traefik_ingress();
        assert_eq!(ingress["spec"]["tls"][0]["secretName"], "rustfs-tls");
        assert_eq!(ingress["spec"]["ingressClassName"], TRAEFIK_CLASS);
    }

    #[test]
    fn the_gateway_api_crds_stay_when_the_cluster_has_them() {
        let all = "\
---
apiVersion: apiextensions.k8s.io/v1
kind: CustomResourceDefinition
metadata: {name: envoyproxies.gateway.envoyproxy.io}
spec: {group: gateway.envoyproxy.io}
---
apiVersion: apiextensions.k8s.io/v1
kind: CustomResourceDefinition
metadata: {name: gateways.gateway.networking.k8s.io}
spec: {group: gateway.networking.k8s.io}
---
apiVersion: apiextensions.k8s.io/v1
kind: CustomResourceDefinition
metadata: {name: tcproutes.gateway.networking.k8s.io}
spec: {group: gateway.networking.k8s.io}
";
        let existing: BTreeSet<String> = [
            "envoyproxies.gateway.envoyproxy.io",
            "gateways.gateway.networking.k8s.io",
        ]
        .map(String::from)
        .into();
        let names: Vec<String> = wanted_crds(all, &existing)
            .unwrap()
            .iter()
            .map(|c| c["metadata"]["name"].as_str().unwrap().to_string())
            .collect();
        assert_eq!(
            names,
            [
                "envoyproxies.gateway.envoyproxy.io",
                "tcproutes.gateway.networking.k8s.io"
            ]
        );
    }

    #[test]
    fn an_envoy_with_an_api_token_is_a_problem() {
        let pod = |automount: bool, audience: &str| {
            json!({"metadata": {"name": "envoy"}, "spec": {
                "automountServiceAccountToken": automount,
                "volumes": [{"name": "sa-token", "projected": {"sources": [
                    {"serviceAccountToken": {"audience": audience, "path": "sa-token"}}
                ]}}],
            }})
        };
        let ok = "envoy-gateway.envoy-gateway-system.svc.cluster.local";
        assert!(token_problems(&pod(false, ok)).is_empty());
        assert_eq!(token_problems(&pod(true, ok)).len(), 1);
        assert_eq!(token_problems(&pod(false, API_AUDIENCES[0])).len(), 1);
        assert_eq!(token_problems(&pod(false, "")).len(), 1);
    }
}
