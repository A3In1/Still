#!/bin/bash
# get-artifact.sh REPO RUN NAME FOLDER
# Downloads a GitHub Actions artifact and unzips it into FOLDER. Unlike `gh run download`, it keeps
# what it already has when the connection drops, and carries on from there.
set -euo pipefail
repo=$1 run=$2 name=$3 dir=$4 zip="$4.zip"
read -r id size < <(gh api "repos/$repo/actions/runs/$run/artifacts?per_page=100" \
  -q ".artifacts[] | select(.name == \"$name\") | \"\(.id) \(.size_in_bytes)\"") || true
[ -n "${id:-}" ] || { echo "No artifact called $name in run $run" >&2; exit 1; }
have() { if [ -f "$zip" ]; then wc -c < "$zip" | tr -d ' '; else echo 0; fi; }
mkdir -p "$(dirname "$dir")"
for try in $(seq 1 40); do
  [ "$(have)" -lt "$size" ] || break
  # A fresh link each time: they last a few minutes. The token goes to GitHub only, through stdin.
  link=$(printf 'header = "Authorization: Bearer %s"\n' "$(gh auth token)" |
    curl -sS -K - -m 60 -o /dev/null -w '%{redirect_url}' \
      "https://api.github.com/repos/$repo/actions/artifacts/$id/zip") || true
  if [ -n "$link" ]; then
    # Give up on a stalled connection after 30 seconds and start again from where it stopped.
    curl -sS -C - --connect-timeout 30 --speed-limit 1000 --speed-time 30 -o "$zip" "$link" || true
  fi
  echo "$name: $(($(have) / 1048576)) of $((size / 1048576)) MB" >&2
  [ "$(have)" -ge "$size" ] || sleep 5
done
unzip -tq "$zip" >/dev/null || { echo "$name did not finish downloading; run this again to carry on" >&2; exit 1; }
rm -rf "$dir.new"; unzip -q "$zip" -d "$dir.new"; rm -rf "$dir"; mv "$dir.new" "$dir"; rm -f "$zip"
