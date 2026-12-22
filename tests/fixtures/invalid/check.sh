#!/usr/bin/env bash
# Checks that the API server rejects each file here for the reason in its first line
set -uo pipefail

status=0
for file in "$(dirname "$0")"/*.yaml; do
  reason="$(head -n 1 "$file" | cut -c 3-)"
  if output="$(kubectl create --dry-run=server --filename "$file" 2>&1)"; then
    echo "accepted: $file"
    status=1
  elif [[ "$output" != *"$reason"* ]]; then
    echo "rejected for another reason: $file: $output"
    status=1
  fi
done
exit "$status"
