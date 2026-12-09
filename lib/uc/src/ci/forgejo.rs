// License-Identifier: HGL
// Copyright (C) The Usecode Authors (see AUTHORS)

//! The part of Forgejo's API (15 and up) `uc ci` uses: the jobs waiting
//! for a runner in a scope, and ephemeral runners, registered for one job
//! and removed by Forgejo once it is done.

use super::{Job, Runner};
use anyhow::{Context, Result, bail};
use serde::Deserialize;
use serde_json::{Value, json};
use std::time::Duration;

/// Forgejo's API at `url`, as the holder of `token`.
pub struct Forgejo {
    client: reqwest::Client,
    api: String,
    token: String,
}

/// A runner in a scope's list.
#[derive(Debug, Clone, Deserialize)]
pub struct RunnerInfo {
    pub id: i64,
    #[serde(default)]
    pub name: String,
}

impl Forgejo {
    pub fn new(url: &str, token: &str) -> Result<Self> {
        // graviola is pure Rust, see `kube::cloudflare::client`.
        let _ = rustls_graviola::default_provider().install_default();
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(30))
            .build()
            .context("making the HTTP client")?;
        Ok(Self {
            client,
            api: format!("{}/api/v1", url.trim_end_matches('/')),
            token: token.trim().to_string(),
        })
    }

    async fn send(
        &self,
        method: reqwest::Method,
        path: &str,
        query: &[(&str, String)],
        body: Option<Value>,
    ) -> Result<(u16, String)> {
        let what = format!("{method} {path}");
        let mut req = self
            .client
            .request(method, format!("{}{path}", self.api))
            .header("Authorization", format!("token {}", self.token))
            .header("Accept", "application/json")
            .query(query);
        if let Some(body) = body {
            req = req.json(&body);
        }
        let resp = req.send().await.with_context(|| what.clone())?;
        let status = resp.status().as_u16();
        let text = resp.text().await.with_context(|| what.clone())?;
        Ok((status, text))
    }

    async fn ok(
        &self,
        method: reqwest::Method,
        path: &str,
        query: &[(&str, String)],
        body: Option<Value>,
    ) -> Result<String> {
        let (status, text) = self.send(method.clone(), path, query, body).await?;
        if !(200..300).contains(&status) {
            bail!("{method} {path}: {status} {}", text.trim());
        }
        Ok(text)
    }

    /// The jobs waiting or running in `scope` (an API path, see
    /// [`super::scope_path`]) that a runner with `labels` could take.
    pub async fn jobs(&self, scope: &str, labels: &[String]) -> Result<Vec<Job>> {
        let path = format!("{scope}/actions/runners/jobs");
        let text = self
            .ok(
                reqwest::Method::GET,
                &path,
                &[("labels", labels.join(","))],
                None,
            )
            .await?;
        let jobs: Option<Vec<Job>> =
            serde_json::from_str(&text).with_context(|| format!("reading GET {path}"))?;
        Ok(jobs.unwrap_or_default())
    }

    /// Registers an ephemeral runner named `name` in `scope`.
    pub async fn register(&self, scope: &str, name: &str, description: &str) -> Result<Runner> {
        let path = format!("{scope}/actions/runners");
        let body = json!({"name": name, "description": description, "ephemeral": true});
        let text = self
            .ok(reqwest::Method::POST, &path, &[], Some(body))
            .await?;
        serde_json::from_str(&text).with_context(|| format!("reading POST {path}"))
    }

    /// The runners registered in `scope` itself.
    pub async fn runners(&self, scope: &str) -> Result<Vec<RunnerInfo>> {
        let path = format!("{scope}/actions/runners");
        let mut all = Vec::new();
        for page in 1.. {
            let query = [
                ("visible", "false".to_string()),
                ("limit", "50".to_string()),
                ("page", page.to_string()),
            ];
            let text = self.ok(reqwest::Method::GET, &path, &query, None).await?;
            let found = parse_runners(&text).with_context(|| format!("reading GET {path}"))?;
            let last = found.len() < 50;
            all.extend(found);
            if last {
                break;
            }
        }
        Ok(all)
    }

    /// Removes runner `id` from `scope`; one that is gone already is fine.
    pub async fn unregister(&self, scope: &str, id: i64) -> Result<()> {
        let path = format!("{scope}/actions/runners/{id}");
        let (status, text) = self.send(reqwest::Method::DELETE, &path, &[], None).await?;
        if status != 404 && !(200..300).contains(&status) {
            bail!("DELETE {path}: {status} {}", text.trim());
        }
        Ok(())
    }
}

/// The runners in a list, which is an array, or an object with one in
/// `runners` or `data`.
fn parse_runners(text: &str) -> Result<Vec<RunnerInfo>> {
    let v: Value = serde_json::from_str(text)?;
    let list = if v.is_array() {
        v
    } else if v["runners"].is_array() {
        v["runners"].clone()
    } else if v["data"].is_array() {
        v["data"].clone()
    } else {
        Value::Array(vec![])
    };
    Ok(serde_json::from_value(list)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_api_answers() {
        // As Forgejo 15 answers GET .../actions/runners/jobs.
        let text = r#"[{"id":301,"attempt":1,"handle":"9d52c7d8","repo_id":1,"owner_id":1,
            "name":"test","needs":null,"runs_on":["debian"],"task_id":0,"status":"waiting"}]"#;
        let jobs: Option<Vec<Job>> = serde_json::from_str(text).unwrap();
        let jobs = jobs.unwrap();
        assert_eq!(jobs[0].handle, "9d52c7d8");
        assert_eq!(jobs[0].runs_on.as_deref().unwrap(), ["debian"]);
        let none: Option<Vec<Job>> = serde_json::from_str("null").unwrap();
        assert!(none.is_none());
        let r: Runner = serde_json::from_str(r#"{"id":5,"uuid":"u","token":"t"}"#).unwrap();
        assert_eq!(r.id, 5);
        assert_eq!(parse_runners(r#"[{"id":1,"name":"a"}]"#).unwrap()[0].id, 1);
        assert_eq!(
            parse_runners(r#"{"runners":[{"id":2,"name":"b"}]}"#).unwrap()[0].name,
            "b"
        );
        assert!(parse_runners("{}").unwrap().is_empty());
    }
}
