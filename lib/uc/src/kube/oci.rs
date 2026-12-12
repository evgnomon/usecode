// License-Identifier: HGL
// Copyright (C) The Usecode Authors (see AUTHORS)

//! Copying an image from one registry to another over the OCI
//! distribution API, so the cluster can pull what a role needs from its own
//! registry (`registry_host`) instead of a public one.
//!
//! Only one image manifest, by digest, is copied: the bytes stay as they
//! are, so the digest a role pins works for both copies. Every manifest
//! and blob is checked against its digest on the way.

use anyhow::{Context, Result, bail};
use base64::Engine;
use reqwest::header::{ACCEPT, AUTHORIZATION, CONTENT_TYPE, LOCATION, WWW_AUTHENTICATE};
use reqwest::{Method, RequestBuilder, Response, StatusCode};
use serde::Deserialize;
use sha2::{Digest, Sha256};

/// The manifests a copy takes: one image, OCI or Docker.
const MANIFEST_TYPES: &str = "application/vnd.oci.image.manifest.v1+json, application/vnd.docker.distribution.manifest.v2+json";

/// One repository on a registry, and how to get in.
pub struct Repo {
    host: String,
    name: String,
    login: Option<(String, String)>,
    /// The `Authorization` that worked, once a request was turned down.
    auth: Option<String>,
}

impl Repo {
    /// `name` on `host` (`ghcr.io`, `corazawaf/coraza-proxy-wasm`), with a
    /// login or none.
    pub fn new(host: &str, name: &str, login: Option<(String, String)>) -> Repo {
        Repo {
            host: host.to_string(),
            name: name.to_string(),
            login,
            auth: None,
        }
    }

    fn url(&self, path: &str) -> String {
        format!("https://{}/v2/{}/{path}", self.host, self.name)
    }

    /// Sends a request, and once more with credentials when the registry
    /// asks for them.
    async fn send(
        &mut self,
        method: Method,
        url: &str,
        build: impl Fn(RequestBuilder) -> RequestBuilder,
    ) -> Result<Response> {
        let client = super::cloudflare::client();
        let request = |auth: &Option<String>| {
            let mut r = client.request(method.clone(), url);
            if let Some(auth) = auth {
                r = r.header(AUTHORIZATION, auth);
            }
            build(r)
        };
        let what = format!("{method} {url}");
        let resp = request(&self.auth).send().await.context(what.clone())?;
        if resp.status() != StatusCode::UNAUTHORIZED {
            return Ok(resp);
        }
        let challenge = resp
            .headers()
            .get(WWW_AUTHENTICATE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default()
            .to_string();
        self.auth = Some(self.authorize(&challenge).await?);
        request(&self.auth).send().await.context(what)
    }

    /// The `Authorization` a 401's `WWW-Authenticate` asks for: the login
    /// itself for `Basic`, or a token from the realm for `Bearer`
    /// (anonymous without a login, as ghcr.io gives public images).
    async fn authorize(&self, challenge: &str) -> Result<String> {
        let b64 = &base64::engine::general_purpose::STANDARD;
        let (scheme, params) = challenge.split_once(' ').unwrap_or((challenge, ""));
        if scheme.eq_ignore_ascii_case("basic") {
            let Some((user, password)) = &self.login else {
                bail!("{} wants a login", self.host);
            };
            return Ok(format!(
                "Basic {}",
                b64.encode(format!("{user}:{password}"))
            ));
        }
        if !scheme.eq_ignore_ascii_case("bearer") {
            bail!(
                "{} asks for {challenge:?}, which uc can't answer",
                self.host
            );
        }
        let params = challenge_params(params);
        let param = |key: &str| {
            params
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(key))
                .map(|(_, v)| v.as_str())
        };
        let realm = param("realm").context("a Bearer challenge with no realm")?;
        let mut query = Vec::new();
        if let Some(service) = param("service") {
            query.push(("service", service.to_string()));
        }
        let scope = param("scope")
            .map(str::to_string)
            .unwrap_or_else(|| format!("repository:{}:pull", self.name));
        query.push(("scope", scope));
        let mut request = super::cloudflare::client().get(realm).query(&query);
        if let Some((user, password)) = &self.login {
            request = request.basic_auth(user, Some(password));
        }
        let resp = request
            .send()
            .await
            .with_context(|| format!("GET {realm}"))?;
        if !resp.status().is_success() {
            bail!("{realm} gave no token: {}", resp.status());
        }
        #[derive(Deserialize)]
        struct Token {
            token: Option<String>,
            access_token: Option<String>,
        }
        let token: Token = resp.json().await.context("reading the registry's token")?;
        let token = token
            .token
            .or(token.access_token)
            .context("the registry's answer has no token")?;
        Ok(format!("Bearer {token}"))
    }

    async fn has(&mut self, kind: &str, digest: &str) -> Result<bool> {
        let url = self.url(&format!("{kind}/{digest}"));
        let resp = self
            .send(Method::HEAD, &url, |r| r.header(ACCEPT, MANIFEST_TYPES))
            .await?;
        match resp.status() {
            s if s.is_success() => Ok(true),
            StatusCode::NOT_FOUND => Ok(false),
            s => bail!("HEAD {url}: {s}"),
        }
    }

    /// Whether the repository has the manifest `digest`.
    pub async fn has_manifest(&mut self, digest: &str) -> Result<bool> {
        self.has("manifests", digest).await
    }

    /// `kind/digest`'s bytes and type, checked against the digest.
    async fn get(&mut self, kind: &str, digest: &str) -> Result<(String, Vec<u8>)> {
        let url = self.url(&format!("{kind}/{digest}"));
        let resp = self
            .send(Method::GET, &url, |r| r.header(ACCEPT, MANIFEST_TYPES))
            .await?;
        if !resp.status().is_success() {
            bail!("GET {url}: {}", resp.status());
        }
        let media_type = resp
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default()
            .to_string();
        let bytes = resp.bytes().await.with_context(|| format!("GET {url}"))?;
        let got = digest_of(&bytes);
        if got != digest {
            bail!("{url} is {got}, not {digest}");
        }
        Ok((media_type, bytes.to_vec()))
    }

    /// Uploads a blob in one go: POST for an upload, then PUT the bytes.
    async fn put_blob(&mut self, digest: &str, bytes: Vec<u8>) -> Result<()> {
        let url = self.url("blobs/uploads/");
        let resp = self
            .send(Method::POST, &url, |r| r.header("Content-Length", "0"))
            .await?;
        if resp.status() != StatusCode::ACCEPTED {
            bail!("POST {url}: {}", resp.status());
        }
        let location = resp
            .headers()
            .get(LOCATION)
            .and_then(|v| v.to_str().ok())
            .context("the registry gave no upload location")?;
        let mut upload = if location.starts_with('/') {
            format!("https://{}{location}", self.host)
        } else {
            location.to_string()
        };
        upload.push(if upload.contains('?') { '&' } else { '?' });
        upload.push_str(&format!("digest={digest}"));
        let resp = self
            .send(Method::PUT, &upload, |r| {
                r.header(CONTENT_TYPE, "application/octet-stream")
                    .body(bytes.clone())
            })
            .await?;
        if resp.status() != StatusCode::CREATED {
            bail!("uploading {digest} to {}: {}", self.host, resp.status());
        }
        Ok(())
    }

    async fn put_manifest(
        &mut self,
        reference: &str,
        media_type: &str,
        bytes: &[u8],
    ) -> Result<()> {
        let url = self.url(&format!("manifests/{reference}"));
        let resp = self
            .send(Method::PUT, &url, |r| {
                r.header(CONTENT_TYPE, media_type).body(bytes.to_vec())
            })
            .await?;
        if !resp.status().is_success() {
            bail!("PUT {url}: {}", resp.status());
        }
        Ok(())
    }
}

/// The blobs an image manifest names: its config and its layers.
#[derive(Deserialize)]
struct Manifest {
    config: Descriptor,
    #[serde(default)]
    layers: Vec<Descriptor>,
}

#[derive(Deserialize)]
struct Descriptor {
    digest: String,
}

/// Copies the image manifest `digest` and its blobs from `from` to `to`,
/// and tags it `tag` there. Blobs `to` has already are left alone.
pub async fn copy(from: &mut Repo, to: &mut Repo, digest: &str, tag: &str) -> Result<()> {
    let (media_type, manifest) = from.get("manifests", digest).await?;
    let parsed: Manifest = serde_json::from_slice(&manifest)
        .with_context(|| format!("{digest} is not one image's manifest"))?;
    for blob in std::iter::once(&parsed.config).chain(&parsed.layers) {
        if to.has("blobs", &blob.digest).await? {
            continue;
        }
        let (_, bytes) = from.get("blobs", &blob.digest).await?;
        to.put_blob(&blob.digest, bytes).await?;
    }
    to.put_manifest(digest, &media_type, &manifest).await?;
    to.put_manifest(tag, &media_type, &manifest).await
}

/// `sha256:<hex>` of `bytes`.
fn digest_of(bytes: &[u8]) -> String {
    let hash = Sha256::digest(bytes);
    let hex: String = hash.iter().map(|b| format!("{b:02x}")).collect();
    format!("sha256:{hex}")
}

/// The `key="value"` pairs of a challenge, after its scheme.
fn challenge_params(params: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut rest = params.trim();
    while let Some((key, after)) = rest.split_once('=') {
        let key = key.trim().trim_start_matches(',').trim().to_string();
        let after = after.trim_start();
        let (value, next) = if let Some(quoted) = after.strip_prefix('"') {
            quoted.split_once('"').unwrap_or((quoted, ""))
        } else {
            after.split_once(',').unwrap_or((after, ""))
        };
        out.push((key, value.to_string()));
        rest = next.trim_start_matches(',').trim();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bearer_challenge_is_read() {
        let got = challenge_params(
            r#"realm="https://ghcr.io/token",service="ghcr.io",scope="repository:corazawaf/coraza-proxy-wasm:pull""#,
        );
        assert_eq!(
            got,
            [
                ("realm".into(), "https://ghcr.io/token".into()),
                ("service".into(), "ghcr.io".into()),
                (
                    "scope".into(),
                    "repository:corazawaf/coraza-proxy-wasm:pull".into()
                ),
            ]
        );
        assert_eq!(
            challenge_params(r#"realm="Registry Realm""#),
            [("realm".to_string(), "Registry Realm".to_string())]
        );
    }

    /// Reads a public image from ghcr.io, with an anonymous token:
    /// `cargo test --lib kube::oci -- --ignored`.
    #[tokio::test]
    #[ignore = "reaches ghcr.io"]
    async fn a_public_image_is_read_from_ghcr() {
        let digest = "sha256:65d6009b9da2e8965e592a08b74a86725435fc01aa39c756dce0bd5ea64b3f4e";
        let mut repo = Repo::new("ghcr.io", "corazawaf/coraza-proxy-wasm", None);
        assert!(repo.has_manifest(digest).await.unwrap());
        let (_, manifest) = repo.get("manifests", digest).await.unwrap();
        let manifest: Manifest = serde_json::from_slice(&manifest).unwrap();
        let (_, layer) = repo.get("blobs", &manifest.layers[0].digest).await.unwrap();
        assert!(layer.len() > 1_000_000);
    }

    #[test]
    fn a_digest_is_the_sha256_of_the_bytes() {
        assert_eq!(
            digest_of(b""),
            "sha256:e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
    }
}
