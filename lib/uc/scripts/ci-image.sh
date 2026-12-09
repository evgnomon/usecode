#!/bin/bash
# License-Identifier: HGL
# Copyright (C) The Usecode Authors (see AUTHORS)
#
# The image of `uc ci`'s controller (ci/Containerfile).
#
#   ci-image.sh build <static uc-ci> <local image> <tag>
#   ci-image.sh push <local image> <tag> [registry host]
#
# push sends it to the cluster's own registry as usecode-ci:<tag> and
# :latest, logging podman in with the login the cluster keeps in
# registry/registry-auth. Without a registry host it's registry_host from
# the user config (`uc ws registry`).
set -euo pipefail

here=$(cd "$(dirname "$0")/.." && pwd)

case $1 in
build)
  binary=$2 image=$3 tag=$4
  context=$(mktemp -d)
  trap 'rm -rf "$context"' EXIT
  install -m 0755 "$binary" "$context/uc-ci"
  cp "$here/ci/Containerfile" "$context/Containerfile"
  podman build --network=host -t "$image:$tag" -f "$context/Containerfile" "$context"
  ;;
push)
  image=$2 tag=$3
  registry=${4:-$(uc ws registry)}
  secret() {
    kubectl -n registry get secret registry-auth -o "jsonpath={.data.$1}" | base64 -d
  }
  secret password | podman login "$registry" -u "$(secret username)" --password-stdin
  for t in "$tag" latest; do
    podman tag "$image:$tag" "$registry/usecode-ci:$t"
    podman push "$registry/usecode-ci:$t"
  done
  echo "pushed $registry/usecode-ci:$tag; \`uc ci enable\` runs it"
  ;;
*)
  echo "usage: $0 build BINARY IMAGE TAG | push IMAGE TAG [REGISTRY]" >&2
  exit 2
  ;;
esac
