#!/bin/bash
# License-Identifier: HGL
# Copyright (C) The Usecode Authors (see AUTHORS)
#
# Pushes the workspace image to the cluster's own registry (the `registry`
# role), as <tag> and latest, logging podman in with the login the
# cluster keeps in registry/registry-auth.
#
#   push.sh <local image> <tag> [registry host]
#
# Without a registry host it's registry_host from the user config, the one
# `uc ws up` pulls from (`uc ws registry`).
set -euo pipefail

image=$1
tag=$2
registry=${3:-$(uc ws registry)}
secret() {
  kubectl -n registry get secret registry-auth -o "jsonpath={.data.$1}" | base64 -d
}

secret password | podman login "$registry" -u "$(secret username)" --password-stdin
for t in "$tag" latest; do
  podman tag "$image:$tag" "$registry/usecode-base:$t"
  podman push "$registry/usecode-base:$t"
done
