// License-Identifier: HGL
// Copyright (C) The Usecode Authors (see AUTHORS)

//! The release version for `--version`, shared by the crates' build
//! scripts (`#[path = "../version.rs"] mod version;`). The .deb takes its
//! version from the git tag (see lib/uc/Makefile), so the binaries do too:
//! `version::emit()` sets `USECODE_VERSION` to `git describe --tags --match
//! 'v*'` without the `v` (`0.4.3` on the tag, `0.4.3-21-g9ada515` after
//! it), or to the crate's version outside a git checkout.

use std::path::{Path, PathBuf};
use std::process::Command;

pub fn emit() {
    let version = git(&["describe", "--tags", "--match", "v*"])
        .map(|v| v.strip_prefix('v').unwrap_or(&v).to_string())
        .unwrap_or_else(|| std::env::var("CARGO_PKG_VERSION").unwrap());
    println!("cargo:rustc-env=USECODE_VERSION={version}");
    for path in watched() {
        println!("cargo:rerun-if-changed={}", path.display());
    }
}

/// What moves `git describe`: HEAD, the branch it points to and the tags.
/// Only files that exist: cargo reruns every time for one that doesn't.
fn watched() -> Vec<PathBuf> {
    let (Some(git_dir), Some(common)) = (
        git(&["rev-parse", "--absolute-git-dir"]),
        git(&["rev-parse", "--path-format=absolute", "--git-common-dir"]),
    ) else {
        return Vec::new();
    };
    let (git_dir, common) = (Path::new(&git_dir), Path::new(&common));
    let mut paths = vec![
        git_dir.join("HEAD"),
        common.join("packed-refs"),
        common.join("refs/tags"),
    ];
    if let Some(branch) = git(&["symbolic-ref", "-q", "HEAD"]) {
        paths.push(common.join(branch));
    }
    paths.retain(|p| p.exists());
    paths
}

fn git(args: &[&str]) -> Option<String> {
    let out = Command::new("git")
        .args(args)
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .ok()?;
    let s = String::from_utf8(out.stdout).ok()?.trim().to_string();
    (out.status.success() && !s.is_empty()).then_some(s)
}
