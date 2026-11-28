// License-Identifier: HGL
// Copyright (C) The Usecode Authors (see AUTHORS)

//! SSH logins, as a daemon module: keys only.
//!
//! Bots guess passwords on every public SSH port all day, so the module
//! turns password logins off with a drop-in of its own,
//! [`DROP_IN`], that sshd reads before the rest of its config (the first
//! value it reads for a keyword wins). Root keeps logging in with a key.
//!
//! It never locks you out: it waits while no account on the host has an
//! `authorized_keys` to log in with, and a drop-in sshd doesn't accept
//! (`sshd -t`) is taken back before sshd is reloaded. Reloading keeps the
//! sessions that are open.
//!
//! `password_login = true` in [`SETTINGS_PATH`] leaves password logins to
//! sshd's own config again (the drop-in is removed). No file means keys
//! only. A host without sshd has nothing to do.

use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::SystemTime;

use serde::{Deserialize, Serialize};

use crate::daemon::{Module, host};
use crate::error::{Context, Result};

/// The module's sshd drop-in. `10-` sorts before what images ship (e.g.
/// `50-cloud-init.conf`), so its values win.
pub const DROP_IN: &str = "/etc/ssh/sshd_config.d/10-usecode.conf";

/// Where the settings live on a host.
pub const SETTINGS_PATH: &str = "/etc/uc/ssh.toml";

const SSHD: &str = "/usr/sbin/sshd";

/// The drop-in's contents.
pub const KEYS_ONLY: &str = "\
# Written by the usecode daemon: SSH logins with keys only. Bots guess
# passwords on every public SSH port. Set password_login = true in
# /etc/uc/ssh.toml to leave passwords to sshd's own config.
PasswordAuthentication no
KbdInteractiveAuthentication no
PermitRootLogin prohibit-password
";

/// What the settings file says.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Settings {
    /// Allow password logins (sshd's own config decides). Off by default.
    #[serde(default)]
    pub password_login: bool,
}

impl Settings {
    /// The settings at `path`; no file is the default, keys only.
    pub fn load(path: &str) -> Result<Settings> {
        match fs::read_to_string(path) {
            Ok(body) => toml::from_str(&body).with_ctx(|| format!("parse {path}")),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Settings::default()),
            Err(e) => bail!("read {path}: {e}"),
        }
    }
}

#[derive(Default)]
pub struct Ssh {
    /// The files as they were when the module last converged; `None`
    /// while it hasn't, so every tick tries again.
    converged: Option<Stamp>,
}

impl Module for Ssh {
    fn name(&self) -> &'static str {
        "ssh"
    }

    fn reconcile(&mut self, force: bool) -> Result<()> {
        let stamp = Stamp::now();
        if !force && self.converged.as_ref() == Some(&stamp) {
            return Ok(());
        }
        self.converged = None;

        if !Path::new(SSHD).exists() {
            if force {
                eprintln!("ssh: no sshd on this host; nothing to do");
            }
            self.converged = Some(stamp);
            return Ok(());
        }

        let settings = Settings::load(SETTINGS_PATH)?;
        let current = fs::read_to_string(DROP_IN).ok();
        if settings.password_login {
            if current.is_some() {
                fs::remove_file(DROP_IN).with_ctx(|| format!("remove {DROP_IN}"))?;
                check_and_reload(current.as_deref())?;
            }
            if force || current.is_some() {
                eprintln!("ssh: password logins as sshd's own config says ({SETTINGS_PATH})");
            }
            self.converged = Some(Stamp::now());
            return Ok(());
        }

        if current.as_deref() != Some(KEYS_ONLY) {
            if !any_authorized_keys() {
                eprintln!(
                    "ssh: waiting for an authorized_keys on this host before turning password \
                     logins off, so it stays reachable"
                );
                return Ok(());
            }
            host::ensure_dir("/etc/ssh/sshd_config.d", 0o755)?;
            host::put(DROP_IN, KEYS_ONLY.as_bytes(), 0o644)?;
            check_and_reload(current.as_deref())?;
            eprintln!("ssh: keys only, password logins are off ({DROP_IN})");
        } else if force {
            eprintln!("ssh: keys only, password logins are off");
        }
        self.converged = Some(Stamp::now());
        Ok(())
    }

    fn stop(&mut self) -> Result<()> {
        // Keys only stays when the daemon stops: going back to passwords
        // would open the host up because the daemon went away.
        Ok(())
    }
}

/// Have sshd check its whole config with the drop-in as it is now. If it
/// refuses it, put `previous` back (or no drop-in) and fail; else reload
/// a running sshd, which keeps the open sessions.
fn check_and_reload(previous: Option<&str>) -> Result<()> {
    let out = Command::new(SSHD)
        .arg("-t")
        .stdin(Stdio::null())
        .output()
        .ctx("run sshd -t")?;
    if !out.status.success() {
        match previous {
            Some(body) => {
                host::put(DROP_IN, body.as_bytes(), 0o644)?;
            }
            None => {
                let _ = fs::remove_file(DROP_IN);
            }
        }
        bail!(
            "sshd -t refused the config, so {DROP_IN} was put back: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    // Debian's unit is ssh.service, others call it sshd.service. One that
    // isn't running (socket activation) reads its config on the next
    // connection anyway.
    for unit in ["ssh", "sshd"] {
        if active(unit) {
            return host::systemctl(&["reload", unit]);
        }
    }
    Ok(())
}

fn active(unit: &str) -> bool {
    Command::new("systemctl")
        .args(["is-active", "--quiet", unit])
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

/// Whether any account on the host has a key to log in with: root's or
/// one under /home.
fn any_authorized_keys() -> bool {
    let has_keys = |path: &Path| {
        fs::read_to_string(path).is_ok_and(|body| {
            body.lines()
                .any(|l| !l.trim().is_empty() && !l.trim_start().starts_with('#'))
        })
    };
    if has_keys(Path::new("/root/.ssh/authorized_keys")) {
        return true;
    }
    fs::read_dir("/home").is_ok_and(|homes| {
        homes
            .flatten()
            .any(|home| has_keys(&home.path().join(".ssh/authorized_keys")))
    })
}

/// When the files the module depends on last changed.
#[derive(PartialEq, Eq)]
struct Stamp([Option<SystemTime>; 2]);

impl Stamp {
    fn now() -> Stamp {
        let mtime = |p: &str| fs::metadata(p).and_then(|m| m.modified()).ok();
        Stamp([mtime(SETTINGS_PATH), mtime(DROP_IN)])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_settings_means_keys_only() {
        assert!(
            !Settings::load("/nonexistent/ssh.toml")
                .unwrap()
                .password_login
        );
        let opted_out: Settings = toml::from_str("password_login = true").unwrap();
        assert!(opted_out.password_login);
    }

    #[test]
    fn the_drop_in_turns_passwords_off_and_keeps_root_on_keys() {
        assert!(KEYS_ONLY.contains("\nPasswordAuthentication no\n"));
        assert!(KEYS_ONLY.contains("\nKbdInteractiveAuthentication no\n"));
        assert!(KEYS_ONLY.contains("\nPermitRootLogin prohibit-password\n"));
    }
}
