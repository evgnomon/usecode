// License-Identifier: HGL
// Copyright (C) The Usecode Authors (see AUTHORS)

//! The Kubernetes API from inside a pod, as its service account: the few
//! calls the controller makes (list, create and delete pods and secrets),
//! straight over HTTPS, so its image needs no kubectl.

use anyhow::{Context, Result, bail};
use serde_json::Value;
use std::time::Duration;

const SERVICE_ACCOUNT: &str = "/var/run/secrets/kubernetes.io/serviceaccount";

pub struct Kube {
    client: reqwest::Client,
    base: String,
}

impl Kube {
    /// The API server the pod's environment names, trusting the cluster's
    /// CA only.
    pub fn in_cluster() -> Result<Self> {
        let host = std::env::var("KUBERNETES_SERVICE_HOST")
            .context("KUBERNETES_SERVICE_HOST is not set: `uc ci serve` runs in the cluster")?;
        let port = std::env::var("KUBERNETES_SERVICE_PORT").unwrap_or_else(|_| "443".into());
        let host = if host.contains(':') {
            format!("[{host}]")
        } else {
            host
        };
        let ca = std::fs::read(format!("{SERVICE_ACCOUNT}/ca.crt"))
            .context("reading the service account's CA")?;
        let ca = reqwest::Certificate::from_pem(&ca).context("reading the cluster's CA")?;
        // graviola is pure Rust, see `kube::cloudflare::client`.
        let _ = rustls_graviola::default_provider().install_default();
        let client = reqwest::Client::builder()
            .tls_certs_only([ca])
            .timeout(Duration::from_secs(30))
            .build()
            .context("making the HTTP client")?;
        Ok(Self {
            client,
            base: format!("https://{host}:{port}"),
        })
    }

    /// The token is read for each call: the kubelet renews it.
    async fn send(
        &self,
        method: reqwest::Method,
        path: &str,
        body: Option<&Value>,
    ) -> Result<(u16, String)> {
        let token = std::fs::read_to_string(format!("{SERVICE_ACCOUNT}/token"))
            .context("reading the service account's token")?;
        let mut req = self
            .client
            .request(method.clone(), format!("{}{path}", self.base))
            .bearer_auth(token.trim());
        if let Some(body) = body {
            req = req.json(body);
        }
        let resp = req
            .send()
            .await
            .with_context(|| format!("{method} {path}"))?;
        let status = resp.status().as_u16();
        Ok((status, resp.text().await?))
    }

    /// The `kind`s (`pods`, `secrets`) in `namespace` with `selector`.
    pub async fn list(&self, namespace: &str, kind: &str, selector: &str) -> Result<Value> {
        let selector = selector
            .replace('%', "%25")
            .replace('/', "%2F")
            .replace('=', "%3D")
            .replace(',', "%2C")
            .replace('!', "%21");
        let path = format!("/api/v1/namespaces/{namespace}/{kind}?labelSelector={selector}");
        let (status, text) = self.send(reqwest::Method::GET, &path, None).await?;
        if status != 200 {
            bail!("GET {path}: {status} {}", text.trim());
        }
        serde_json::from_str(&text).with_context(|| format!("reading GET {path}"))
    }

    /// `kind` `name` in `namespace`, `None` when there is none.
    pub async fn get(&self, namespace: &str, kind: &str, name: &str) -> Result<Option<Value>> {
        let path = format!("/api/v1/namespaces/{namespace}/{kind}/{name}");
        let (status, text) = self.send(reqwest::Method::GET, &path, None).await?;
        match status {
            404 => Ok(None),
            200 => serde_json::from_str(&text)
                .map(Some)
                .with_context(|| format!("reading GET {path}")),
            _ => bail!("GET {path}: {status} {}", text.trim()),
        }
    }

    /// The last `lines` lines of `container` in pod `name`.
    pub async fn log_tail(
        &self,
        namespace: &str,
        name: &str,
        container: &str,
        lines: u32,
    ) -> Result<String> {
        let path = format!(
            "/api/v1/namespaces/{namespace}/pods/{name}/log?container={container}&tailLines={lines}"
        );
        let (status, text) = self.send(reqwest::Method::GET, &path, None).await?;
        if status != 200 {
            bail!("GET {path}: {status} {}", text.trim());
        }
        Ok(text)
    }

    /// Makes `object`, a `kind` in `namespace`.
    pub async fn create(&self, namespace: &str, kind: &str, object: &Value) -> Result<()> {
        let path = format!("/api/v1/namespaces/{namespace}/{kind}");
        let (status, text) = self
            .send(reqwest::Method::POST, &path, Some(object))
            .await?;
        if !(200..300).contains(&status) {
            bail!("POST {path}: {status} {}", text.trim());
        }
        Ok(())
    }

    /// Removes `kind` `name` from `namespace`; one that is gone is fine.
    pub async fn delete(&self, namespace: &str, kind: &str, name: &str) -> Result<()> {
        let path = format!("/api/v1/namespaces/{namespace}/{kind}/{name}");
        let (status, text) = self.send(reqwest::Method::DELETE, &path, None).await?;
        if status != 404 && !(200..300).contains(&status) {
            bail!("DELETE {path}: {status} {}", text.trim());
        }
        Ok(())
    }
}
