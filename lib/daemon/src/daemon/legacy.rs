// License-Identifier: HGL
// Copyright (C) The Usecode Authors (see AUTHORS)

//! What a daemon from before the rename of `uc` to `uz` left on a host,
//! taken over or cleared away.
//!
//! [`move_config`] runs before anything reads the settings: `/etc/uc`
//! becomes `/etc/uz`, so the mesh keeps its keys and every module its
//! settings. [`drop_old_chains`] runs once the modules have set their
//! `UZ_*` chains up, and takes out the `UC_*` ones, which a stopped old
//! daemon leaves behind where it keeps its rules (a bastion's firewall,
//! the pods' isolation, the steering).

use std::fs;
use std::path::Path;
use std::process::Command;

const OLD_DIR: &str = "/etc/uc";
const DIR: &str = "/etc/uz";
const OLD_SYSCTL: &str = "/etc/sysctl.d/99-uc-daemon.conf";
const OLD_PREFIX: &str = "UC_";
const TABLES: [&str; 4] = ["filter", "nat", "mangle", "raw"];
const TOOLS: [&str; 2] = ["iptables", "ip6tables"];

/// Whether the old daemon's settings are still in `/etc/uc`.
pub fn has_old_config() -> bool {
    Path::new(OLD_DIR).is_dir() || Path::new(OLD_SYSCTL).exists()
}

/// Move `/etc/uc` to `/etc/uz` when `/etc/uz` has nothing in it yet, and
/// drop the old daemon's sysctl file (the mesh writes its own).
pub fn move_config() {
    if Path::new(OLD_DIR).is_dir() {
        let empty = fs::read_dir(DIR)
            .map(|mut d| d.next().is_none())
            .unwrap_or(true);
        if empty {
            let _ = fs::remove_dir(DIR);
            match fs::rename(OLD_DIR, DIR) {
                Ok(()) => eprintln!("moved {OLD_DIR} to {DIR}"),
                Err(e) => eprintln!("move {OLD_DIR} to {DIR}: {e}"),
            }
        } else {
            eprintln!("{OLD_DIR} left as it is: {DIR} has settings already");
        }
    }
    if Path::new(OLD_SYSCTL).exists() {
        match fs::remove_file(OLD_SYSCTL) {
            Ok(()) => eprintln!("removed {OLD_SYSCTL}"),
            Err(e) => eprintln!("remove {OLD_SYSCTL}: {e}"),
        }
    }
}

/// What the daemon kept under its name before `usecode` became `uzcode`.
const OLD_STATE_DIR: &str = "/var/lib/usecode";
const OLD_SSH_DROP_IN: &str = "/etc/ssh/sshd_config.d/10-usecode.conf";
const OLD_HARDENING: &str = "/var/lib/rancher/k3s/server/manifests/usecode-hardening.yaml";
const OLD_INTERFACE: &str = "wg-usecode";
const INTERFACE: &str = "wg-uzcode";

/// Take over what a usecoded left: its call-home registration in
/// `/var/lib/usecode` moves to [`crate::callhome::STATE_DIR`], the mesh's
/// `wg-usecode` becomes `wg-uzcode` (in the settings, and the old link
/// goes, so the new one can have its port), and its sshd drop-in and k3s
/// manifest go, as the modules write theirs under the new names. Runs
/// in the daemon before the modules, never over ssh: taking the tunnel
/// down there could cut the session doing it.
pub fn move_usecode() {
    let state = crate::callhome::STATE_DIR;
    if Path::new(OLD_STATE_DIR).is_dir() {
        let empty = fs::read_dir(state)
            .map(|mut d| d.next().is_none())
            .unwrap_or(true);
        if empty {
            let _ = fs::remove_dir(state);
            match fs::rename(OLD_STATE_DIR, state) {
                Ok(()) => eprintln!("moved {OLD_STATE_DIR} to {state}"),
                Err(e) => eprintln!("move {OLD_STATE_DIR} to {state}: {e}"),
            }
        } else {
            eprintln!("{OLD_STATE_DIR} left as it is: {state} has a registration already");
        }
    }

    let config = crate::config::DEFAULT_PATH;
    if let Ok(body) = fs::read_to_string(config) {
        let old = format!("interface = \"{OLD_INTERFACE}\"");
        if body.contains(&old) {
            let new = body.replace(&old, &format!("interface = \"{INTERFACE}\""));
            match fs::write(config, new) {
                Ok(()) => eprintln!("{config}: the mesh is {INTERFACE} now"),
                Err(e) => eprintln!("rename the mesh in {config}: {e}"),
            }
        }
    }
    if Path::new(&format!("/sys/class/net/{OLD_INTERFACE}")).exists() {
        match Command::new("ip").args(["link", "del", OLD_INTERFACE]).output() {
            Ok(out) if out.status.success() => eprintln!("removed the old {OLD_INTERFACE}"),
            Ok(out) => eprintln!(
                "ip link del {OLD_INTERFACE}: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            ),
            Err(e) => eprintln!("ip: {e}"),
        }
    }

    for path in [OLD_SSH_DROP_IN, OLD_HARDENING] {
        if Path::new(path).exists() {
            match fs::remove_file(path) {
                Ok(()) => eprintln!("removed {path}"),
                Err(e) => eprintln!("remove {path}: {e}"),
            }
        }
    }
}

/// Take out every `UC_*` chain and the rules that jump to them, in every
/// table of both families.
pub fn drop_old_chains() {
    for tool in TOOLS {
        for table in TABLES {
            let Some(listing) = list(tool, table) else {
                continue;
            };
            let (jumps, chains) = old_rules(&listing);
            for rule in &jumps {
                let mut args = vec!["-w", "-t", table, "-D"];
                args.extend(rule.iter().map(String::as_str));
                ipt(tool, &args);
            }
            for chain in &chains {
                ipt(tool, &["-w", "-t", table, "-F", chain]);
            }
            for chain in &chains {
                ipt(tool, &["-w", "-t", table, "-X", chain]);
            }
            if !chains.is_empty() {
                eprintln!(
                    "{tool} {table}: removed the old chains {}",
                    chains.join(", ")
                );
            }
        }
    }
}

fn list(tool: &str, table: &str) -> Option<String> {
    let out = Command::new(tool)
        .args(["-w", "-t", table, "-S"])
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

fn ipt(tool: &str, args: &[&str]) {
    match Command::new(tool).args(args).output() {
        Ok(out) if out.status.success() => {}
        Ok(out) => eprintln!(
            "{tool} {}: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr).trim()
        ),
        Err(e) => eprintln!("{tool}: {e}"),
    }
}

/// From `iptables -S` output: the rules of other chains that jump to an
/// old chain (without their `-A`), and the old chains themselves.
fn old_rules(listing: &str) -> (Vec<Vec<String>>, Vec<String>) {
    let mut jumps = Vec::new();
    let mut chains = Vec::new();
    for line in listing.lines() {
        let words = split(line);
        match words.first().map(String::as_str) {
            Some("-N") => {
                if let Some(chain) = words.get(1).filter(|c| c.starts_with(OLD_PREFIX)) {
                    chains.push(chain.clone());
                }
            }
            Some("-A") => {
                let in_old = words.get(1).is_some_and(|c| c.starts_with(OLD_PREFIX));
                let to_old = words
                    .windows(2)
                    .any(|w| (w[0] == "-j" || w[0] == "-g") && w[1].starts_with(OLD_PREFIX));
                if to_old && !in_old {
                    jumps.push(words[1..].to_vec());
                }
            }
            _ => {}
        }
    }
    (jumps, chains)
}

/// Words of an `iptables -S` line, `"quoted comments"` kept whole.
fn split(line: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut word = String::new();
    let mut quoted = false;
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' if quoted => word.extend(chars.next()),
            '"' => quoted = !quoted,
            c if c.is_whitespace() && !quoted => {
                if !word.is_empty() {
                    words.push(std::mem::take(&mut word));
                }
            }
            c => word.push(c),
        }
    }
    if !word.is_empty() {
        words.push(word);
    }
    words
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_old_chains_and_the_jumps_to_them() {
        let listing = "-P INPUT ACCEPT\n\
            -N UC_FIREWALL\n\
            -N UZ_FIREWALL\n\
            -N UC_PODS_LOCAL\n\
            -A INPUT -j UC_FIREWALL\n\
            -A INPUT -j UZ_FIREWALL\n\
            -A PREROUTING ! -i wg-uzcode -m comment --comment \"uc-daemon:steer it\" -j UC_PODS_LOCAL\n\
            -A UC_FIREWALL -j UC_PODS_LOCAL\n\
            -A UC_FIREWALL -j DROP\n";
        let (jumps, chains) = old_rules(listing);
        assert_eq!(chains, ["UC_FIREWALL", "UC_PODS_LOCAL"]);
        assert_eq!(jumps.len(), 2);
        assert_eq!(jumps[0], ["INPUT", "-j", "UC_FIREWALL"]);
        assert_eq!(
            jumps[1],
            [
                "PREROUTING",
                "!",
                "-i",
                "wg-uzcode",
                "-m",
                "comment",
                "--comment",
                "uc-daemon:steer it",
                "-j",
                "UC_PODS_LOCAL"
            ]
        );
    }
}
