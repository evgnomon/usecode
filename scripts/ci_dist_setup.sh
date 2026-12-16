#!/bin/bash
# License-Identifier: HGL
# Copyright (C) The uzcode Authors (see AUTHORS)

# Gets a fresh CI job (a uzcode-base pod, see .forgejo/workflows) ready
# for make dist: the apt build deps, uv, pnpm and Go, uz
# and uz-deb-build on PATH (the lib dists pack with uz deb build, which runs
# uz-deb-build), and CPython in /usr/local for vim to link against.
# The build and release workflows both run it, so a dist that would break
# the release breaks the build first. SKIP (as in each_lib.sh) leaves out
# the alacritty and python deps and the CPython build.
# Run from the repo root.

set -euo pipefail

skip=" ${SKIP:-} "
release="${RELEASE:-0}"
profile="${PROFILE:-$([[ "$release" == 1 ]] && echo release || echo fast)}"
bin="$HOME/.local/bin"
uz_bin="$PWD/target/$profile"
export PATH="$bin:$uz_bin:$PATH"
echo "$bin" >>"${GITHUB_PATH:-/dev/null}"
echo "$uz_bin" >>"${GITHUB_PATH:-/dev/null}"

# The uzcode-base image comes without Rust; rust-toolchain.toml picks the
# toolchain and targets once rustup is there.
if ! command -v cargo >/dev/null; then
    curl -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal --default-toolchain none
    export PATH="$HOME/.cargo/bin:$PATH"
    echo "$HOME/.cargo/bin" >>"${GITHUB_PATH:-/dev/null}"
    rustup toolchain install
fi

sudo apt-get update
[[ "$skip" == *" alacritty "* ]] || make -C lib/alacritty build-deps
[[ "$skip" == *" python "* ]] || make -C lib/python build-deps
sudo apt-get install -y --no-install-recommends musl-tools jq \
    libx11-dev libxt-dev libsm-dev libice-dev libselinux1-dev \
    libvirt-dev libisoburn-dev libisofs-dev libburn-dev

# uv for the Python libs, and the pnpm lib/console/package.json names for
# the console (node comes with the uzcode-base image the jobs run in).
command -v uv >/dev/null ||
    curl -LsSf https://astral.sh/uv/install.sh | env UV_INSTALL_DIR="$bin" UV_NO_MODIFY_PATH=1 sh
command -v pnpm >/dev/null ||
    npm install -g --silent --prefix "$HOME/.local" "$(jq -r .packageManager lib/console/package.json)"
# Go for the tools lib/configurator installs with go install.
if ! command -v go >/dev/null; then
    mise install -q go@latest
    go_bin="$(mise where go@latest)/bin"
    export PATH="$go_bin:$PATH"
    echo "$go_bin" >>"${GITHUB_PATH:-/dev/null}"
fi

make -s -C lib/uz build
make -s -C lib/mkdeb link

[[ "$skip" == *" python "* ]] && exit 0
make -s -C lib/python build
sudo env PATH="$PATH" RELEASE="$release" PROFILE="$profile" make -s -C lib/python install
sudo ldconfig
