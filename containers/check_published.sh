#!/usr/bin/env bash
# Checks that the operator's default images are published, and built from what `containers` has now
set -euo pipefail
cd "$(dirname "$0")/.."

for software in onion-balance tor; do
  image=$(grep -oP "^ +default_value = \"\Kghcr\.io/agabani/tor-operator:$software-[0-9.]+(?=\")" src/commands/controller_run/mod.rs)
  revision=$(docker buildx imagetools inspect "$image" --format '{{index (index .Image "linux/amd64").Config.Labels "org.opencontainers.image.revision"}}')
  if ! git diff --exit-code --stat "$revision" HEAD -- "containers/$software"; then
    echo "$image is older than containers/$software: publish it with a new build number"
    exit 1
  fi
done
