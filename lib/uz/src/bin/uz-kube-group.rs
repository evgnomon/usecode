// License-Identifier: HGL
// Copyright (C) The uzcode Authors (see AUTHORS)

//! `uz-kube-group`: `uz kube group`, see [`uz::kube::groups`].

use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::ExitCode;
use uz::kube::cluster::current_context;
use uz::kube::groups::{
    self, CONFIG, Groups, NAMESPACE, check_groups, groups_from_config, groups_path,
    parse_group_nodes, providers_used, read_groups, report, write_groups,
};
use uz::kube::remote::{kubectl, kubectl_stdin};

/// Node groups: every node of the cluster in a group that keeps itself at
/// its size (ADR-0002).
///
/// The groups live in ~/.config/uzcode/kube/<context>/groups.yaml. Each
/// says what its nodes are (controller, worker, ingress or bastion, and
/// their zone), which providers, server types and locations they come
/// from, how many there are, and the Floating IPs they hold. The
/// autoscaler reads them from the cluster.
#[derive(Parser)]
#[command(name = "uz kube group", bin_name = "uz kube group", version = env!("UZCODE_VERSION"), after_help = EXAMPLES)]
struct Cli {
    /// The kubeconfig context [default: the current one].
    #[arg(long, value_name = "NAME", env = "UZ_KUBE_CONTEXT", global = true)]
    context: Option<String>,

    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Each group with its nodes: state, provider, location, age, and
    /// whether each is up to date; then the nodes in no group.
    Ls,
    /// Check the groups in the user config and deliver them to the
    /// cluster, with the providers' credentials (from HCLOUD_TOKEN,
    /// UPCLOUD_TOKEN or the vault, as `uz vm` finds them; never printed).
    Apply {
        /// Deliver the groups only, keeping the credentials the cluster has.
        #[arg(long)]
        no_tokens: bool,
    },
    /// Write the groups the cluster has into the user config.
    Save,
    /// Check the groups in the user config, touching nothing.
    Check,
}

const EXAMPLES: &str = "\
Examples:
  uz kube group                 the groups and their nodes
  uz kube group check           is groups.yaml right?
  uz kube group apply           deliver it to the cluster
  uz kube group save            take back what the cluster has

A group in groups.yaml:

  groups:
    workers:
      role: worker              # controller, worker, ingress or bastion
      zone: worker              # ADR-0001's zone, for workers and ingress
      providers:                # in order of preference
        - name: hetzner
          server_type: cx23
          locations: [nbg1, fsn1]
        - name: upcloud
          server_type: 2xCPU-4GB
          locations: [de-fra1]
      image: debian-13          # the default
      size: 2                   # or min: and max: for workers that scale
      dead_after: 5m            # NotReady this long is dead (10m for controllers)
      max_age: 30d              # older nodes are rotated
      floating_ips:             # every address advertised outside
        - {ip: 203.0.113.7, for: egress, provider: hetzner, location: fsn1}

Controllers go one per location (3 locations or more), ingress and the
bastion are groups of one, each with its Floating IP (a warning until it
has one), and a group of 2 or more spans at least 2 locations. A Floating IP only reaches its own
provider's servers in its network zone (Hetzner) or zone (UpCloud), so
every location of its group has to be there.";

fn main() -> ExitCode {
    if std::env::args().nth(1).as_deref() == Some("--summary") {
        println!("Node groups that keep themselves at their size");
        return ExitCode::SUCCESS;
    }
    let cli = Cli::parse();
    let result = tokio::runtime::Runtime::new()
        .map_err(Into::into)
        .and_then(|rt| rt.block_on(run(cli)));
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("uz kube group: {err:#}");
            ExitCode::FAILURE
        }
    }
}

async fn run(cli: Cli) -> Result<()> {
    let context = cli.context.map_or_else(current_context, Ok)?;
    match cli.command.unwrap_or(Command::Ls) {
        Command::Ls => ls(&context).await,
        Command::Apply { no_tokens } => apply(&context, no_tokens).await,
        Command::Save => save(&context).await,
        Command::Check => check(&context),
    }
}

fn home() -> Result<PathBuf> {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .context("HOME is not set")
}

fn path(context: &str) -> Result<PathBuf> {
    Ok(groups_path(&home()?, context))
}

fn check(context: &str) -> Result<()> {
    let path = path(context)?;
    let groups = read_groups(&path)?;
    println!("{} group(s) in {} make sense", groups.len(), path.display());
    for warning in groups::warnings(&groups) {
        eprintln!("warning: {warning}");
    }
    Ok(())
}

async fn cluster_groups(context: &str) -> Result<Option<Groups>> {
    let out = kubectl(
        context,
        &[
            "-n",
            NAMESPACE,
            "get",
            "configmap",
            CONFIG,
            "--ignore-not-found",
            "-o",
            "json",
        ],
    )
    .await?;
    if out.trim().is_empty() {
        return Ok(None);
    }
    groups_from_config(&serde_json::from_str(&out)?).map(Some)
}

async fn ls(context: &str) -> Result<()> {
    let groups = match cluster_groups(context).await? {
        Some(groups) => groups,
        None => {
            let path = path(context)?;
            let groups = read_groups(&path)?;
            if groups.is_empty() {
                println!(
                    "{context} has no node groups yet; write them in {} and \
                     `uz kube group apply` (see `uz kube group -h`)",
                    path.display()
                );
            } else {
                println!(
                    "{} group(s) in {}, not delivered yet: `uz kube group apply`",
                    groups.len(),
                    path.display()
                );
            }
            groups
        }
    };
    let nodes: Value =
        serde_json::from_str(&kubectl(context, &["get", "nodes", "-o", "json"]).await?)
            .context("reading the cluster's nodes")?;
    let now = chrono::Utc::now().timestamp();
    for line in report(&groups, &parse_group_nodes(&nodes, now)) {
        println!("{line}");
    }
    Ok(())
}

async fn apply(context: &str, no_tokens: bool) -> Result<()> {
    let path = path(context)?;
    let groups = read_groups(&path)?;
    if groups.is_empty() {
        bail!(
            "no groups in {}: write them first (see `uz kube group -h`)",
            path.display()
        );
    }
    check_groups(&groups)?;
    let mut items = vec![groups::namespace(), groups::groups_config(&groups)];
    let mut notes = Vec::new();
    if !no_tokens {
        let mut credentials = BTreeMap::new();
        for provider in providers_used(&groups) {
            match uz::vm::cloud_credentials(&provider) {
                Ok(creds) => {
                    credentials.insert(provider, creds);
                }
                Err(err) => notes.push(format!("no {provider} credentials delivered: {err:#}")),
            }
        }
        if notes.is_empty() {
            items.push(groups::tokens_secret(&credentials));
        }
    }
    let list = json!({"apiVersion": "v1", "kind": "List", "items": items});
    kubectl_stdin(context, &["apply", "-f", "-"], &list.to_string()).await?;
    println!(
        "delivered {} group(s) to {context} ({NAMESPACE}/{CONFIG})",
        groups.len()
    );
    for note in &notes {
        eprintln!("warning: {note}; the cluster keeps the credentials it had");
    }
    for warning in groups::warnings(&groups) {
        eprintln!("warning: {warning}");
    }
    Ok(())
}

async fn save(context: &str) -> Result<()> {
    let Some(groups) = cluster_groups(context).await? else {
        bail!("{context} has no node groups: nothing to save");
    };
    let path = path(context)?;
    write_groups(&path, &groups)?;
    println!(
        "{} group(s) of {context} in {}",
        groups.len(),
        path.display()
    );
    Ok(())
}
