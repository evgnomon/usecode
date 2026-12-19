// License-Identifier: HGL
// Copyright (C) The uzcode Authors (see AUTHORS)

//! Against the real providers: makes two small servers on each, lists them
//! by label, moves a Floating IP between them while they run, powers one
//! off and deletes both. It costs a few cents a run, so it's ignored by
//! default:
//!
//! ```sh
//! HCLOUD_TOKEN=... UPCLOUD_TOKEN=... cargo test -p cloud --test live -- --ignored --nocapture
//! ```
//!
//! A provider without credentials is skipped. UpCloud also takes its API
//! user (`UPCLOUD_USERNAME`, `UPCLOUD_PASSWORD`).
//!
//! The Floating IP: `UZ_CLOUD_TEST_HETZNER_FLOATING_IP` or
//! `UZ_CLOUD_TEST_UPCLOUD_FLOATING_IP`, an address set aside for this test.
//! Without one, the test reserves one and tells you its address to set for
//! the next run (on Hetzner it's found again by its label); nothing here
//! deletes a Floating IP.
//!
//! Where: Hetzner's two servers go to `fsn1` and `nbg1` (one network zone,
//! two locations), UpCloud's both to `UZ_CLOUD_TEST_UPCLOUD_ZONE` (default
//! `de-fra1`), since an UpCloud floating IP stays in its zone.

use std::panic::AssertUnwindSafe;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use futures::FutureExt;

use cloud::{FloatingIp, Labels, Provider, ProviderResult, Server, ServerSpec};
use serde_json::{Value, json};

fn env(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.is_empty())
}

fn credentials(provider: Provider) -> Option<Value> {
    match provider {
        Provider::Hetzner => env("HCLOUD_TOKEN").map(|key| json!({"apiKey": key})),
        Provider::UpCloud => env("UPCLOUD_TOKEN")
            .map(|key| json!({"apiKey": key}))
            .or_else(|| {
                Some(json!({
                    "username": env("UPCLOUD_USERNAME")?,
                    "password": env("UPCLOUD_PASSWORD")?,
                }))
            }),
    }
}

struct Plan {
    server_type: String,
    image: String,
    locations: [String; 2],
}

fn plan(provider: Provider) -> Plan {
    match provider {
        Provider::Hetzner => Plan {
            server_type: env("UZ_CLOUD_TEST_HETZNER_TYPE").unwrap_or("cx23".into()),
            image: "debian-13".into(),
            locations: ["fsn1".into(), "nbg1".into()],
        },
        Provider::UpCloud => {
            let zone = env("UZ_CLOUD_TEST_UPCLOUD_ZONE").unwrap_or("de-fra1".into());
            Plan {
                server_type: env("UZ_CLOUD_TEST_UPCLOUD_PLAN").unwrap_or("1xCPU-1GB".into()),
                image: "debian-13".into(),
                locations: [zone.clone(), zone],
            }
        }
    }
}

fn public_key() -> Option<String> {
    let home = std::env::var("HOME").ok()?;
    ["id_ed25519.pub", "id_ecdsa.pub", "id_rsa.pub"]
        .iter()
        .find_map(|name| std::fs::read_to_string(format!("{home}/.ssh/{name}")).ok())
        .map(|key| key.trim().to_string())
}

fn running(server: &Server) -> bool {
    matches!(server.status.as_str(), "running" | "started")
}

fn off(server: &Server) -> bool {
    matches!(server.status.as_str(), "off" | "stopped")
}

/// Poll `check` every 5 seconds until it holds, for up to `limit`.
async fn wait<F, Fut>(what: &str, limit: Duration, mut check: F) -> ProviderResult<()>
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = ProviderResult<bool>>,
{
    let start = Instant::now();
    loop {
        if check().await? {
            println!("  {what} ({}s)", start.elapsed().as_secs());
            return Ok(());
        }
        assert!(start.elapsed() < limit, "timed out waiting: {what}");
        tokio::time::sleep(Duration::from_secs(5)).await;
    }
}

async fn floating_ip(
    provider: Provider,
    creds: &Value,
    location: &str,
) -> ProviderResult<FloatingIp> {
    let ips = provider.list_floating_ips(creds).await?;
    let var = format!(
        "UZ_CLOUD_TEST_{}_FLOATING_IP",
        provider.name().to_uppercase()
    );
    if let Some(address) = env(&var) {
        return Ok(ips
            .into_iter()
            .find(|ip| ip.ip == address)
            .unwrap_or_else(|| panic!("{var}={address} is not a Floating IP of this account")));
    }
    let labels: Labels = [("uzcode-test".to_string(), "cloud".to_string())].into();
    // The one an earlier run reserved (Hetzner keeps labels on it).
    if let Some(ip) = ips
        .into_iter()
        .find(|ip| ip.server.is_none() && labels.iter().all(|(k, v)| ip.labels.get(k) == Some(v)))
    {
        println!("  using Floating IP {} from an earlier run", ip.ip);
        return Ok(ip);
    }
    let ip = provider
        .create_floating_ip(creds, location, "uzcode-cloud-test", &labels)
        .await?;
    println!(
        "  reserved Floating IP {} for this test; set {var}={} to use it next time",
        ip.ip, ip.ip
    );
    Ok(ip)
}

async fn holder(
    provider: Provider,
    creds: &Value,
    ip: &FloatingIp,
) -> ProviderResult<Option<String>> {
    Ok(provider
        .list_floating_ips(creds)
        .await?
        .into_iter()
        .find(|found| found.id == ip.id)
        .and_then(|found| found.server))
}

async fn exercise(
    provider: Provider,
    creds: &Value,
    run: &Labels,
    name: &str,
) -> ProviderResult<()> {
    let plan = plan(provider);
    let user_data =
        "#cloud-config\nwrite_files:\n  - path: /etc/uzcode-cloud-test\n    content: ok\n";
    let mut servers = Vec::new();
    for (i, location) in plan.locations.iter().enumerate() {
        let spec = ServerSpec {
            provider: provider.name().into(),
            name: format!("{name}-{i}"),
            server_type: plan.server_type.clone(),
            image: plan.image.clone(),
            location: Some(location.clone()),
            ssh_public_key: public_key(),
            user_data: Some(user_data.into()),
            labels: run.clone(),
            ..ServerSpec::default()
        };
        let server = provider.create_server(creds, &spec).await?;
        println!("  created {} in {}", server.name, server.location);
        servers.push(server);
    }

    wait("both running", Duration::from_secs(300), || async {
        let found = provider.list_servers_labeled(creds, run).await?;
        Ok(found.len() == 2 && found.iter().all(running))
    })
    .await?;
    let listed = provider.list_servers_labeled(creds, run).await?;
    let mut ids: Vec<&str> = listed.iter().map(|s| s.id.as_str()).collect();
    ids.sort();
    let mut made: Vec<&str> = servers.iter().map(|s| s.id.as_str()).collect();
    made.sort();
    assert_eq!(ids, made, "listing by label finds exactly the servers made");
    let (a, b) = (&listed[0], &listed[1]);

    let ip = floating_ip(provider, creds, &a.location).await?;
    assert!(Provider::reaches(&ip, a) && Provider::reaches(&ip, b));
    for target in [a, b] {
        provider
            .assign_floating_ip(creds, &ip.id, &target.id)
            .await?;
        wait(
            &format!("{} on {}", ip.ip, target.name),
            Duration::from_secs(60),
            || async {
                Ok(holder(provider, creds, &ip).await?.as_deref() == Some(target.id.as_str()))
            },
        )
        .await?;
    }
    provider.unassign_floating_ip(creds, &ip.id).await?;
    wait(
        &format!("{} free", ip.ip),
        Duration::from_secs(60),
        || async { Ok(holder(provider, creds, &ip).await?.is_none()) },
    )
    .await?;

    provider.power_off(creds, &b.id).await?;
    wait(
        &format!("{} off", b.name),
        Duration::from_secs(180),
        || async {
            let found = provider.list_servers_labeled(creds, run).await?;
            Ok(found.iter().any(|s| s.id == b.id && off(s)))
        },
    )
    .await?;
    // Powering off what's already off is fine.
    provider.power_off(creds, &b.id).await?;

    let prices = provider.prices(creds).await?;
    assert!(
        prices
            .iter()
            .any(|p| p.server_type == plan.server_type && p.hourly > 0.0),
        "{} has a price",
        plan.server_type
    );
    Ok(())
}

/// Delete every server of this run, retrying while UpCloud stops them.
async fn clean_up(provider: Provider, creds: &Value, run: &Labels) {
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(300) {
        let Ok(left) = provider.list_servers_labeled(creds, run).await else {
            tokio::time::sleep(Duration::from_secs(5)).await;
            continue;
        };
        if left.is_empty() {
            println!("  deleted every server of the run");
            return;
        }
        for server in left {
            let _ = provider.delete_server(creds, &server.id).await;
        }
        tokio::time::sleep(Duration::from_secs(5)).await;
    }
    panic!("servers labeled {run:?} are still there: delete them by hand");
}

#[tokio::test]
#[ignore = "makes servers on the real providers"]
async fn servers_floating_ips_power_and_prices() {
    let _ = rustls_graviola::default_provider().install_default();
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let mut ran = 0;
    for provider in [Provider::Hetzner, Provider::UpCloud] {
        let Some(creds) = credentials(provider) else {
            println!("{}: no credentials, skipped", provider.name());
            continue;
        };
        println!("{}:", provider.name());
        let run: Labels = [
            ("uzcode-test".to_string(), "cloud".to_string()),
            ("uzcode-run".to_string(), stamp.to_string()),
        ]
        .into();
        let name = format!("uzcode-cloud-test-{stamp}");
        // Clean up whatever happens, a failed assertion too.
        let result = AssertUnwindSafe(exercise(provider, &creds, &run, &name))
            .catch_unwind()
            .await;
        clean_up(provider, &creds, &run).await;
        match result {
            Ok(result) => result.unwrap(),
            Err(panic) => std::panic::resume_unwind(panic),
        }
        ran += 1;
    }
    assert!(ran > 0, "no provider credentials given");
}
