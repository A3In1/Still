#!/bin/bash
# pick-photos.sh FOLDER OUT.tar
# Copies a small mix of FOLDER's newest photos into a tar: portrait and landscape HEIC, the short
# clips of Live Photos, JPEG/PNG and a few videos. Only reads FOLDER; the originals stay untouched.
set -euo pipefail
from=$1 out=$2
stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT

newest() { # newest EXT... : files by date, newest first
  local args=(); for e in "$@"; do args+=(-o -iname "*.$e"); done
  find "$from" -type f \( "${args[@]:1}" \) ! -path '*/.*' ! -path '*.photoslibrary/*' -print0 |
    xargs -0 stat -f '%m %N' | sort -rn | head -600 | cut -d' ' -f2-
}
copy() { # copy FILE : keeps dates; a second file of the same name gets a number
  local name base n=1; name=$(basename "$1"); base=$name
  while [ -e "$stage/$name" ]; do n=$((n + 1)); name="${base%.*}-$n.${base##*.}"; done
  cp -p "$1" "$stage/$name"
}

portrait=0 landscape=0
while IFS= read -r f; do
  # Spotlight's kMDItemOrientation: 1 is portrait, 0 is landscape, "(null)" when not indexed.
  turned=$(mdls -raw -name kMDItemOrientation "$f" 2>/dev/null || true)
  if [ "$turned" = 1 ] || { [ "$turned" != 0 ] && [ $portrait -lt 15 ]; }; then
    [ $portrait -lt 15 ] || continue; portrait=$((portrait + 1))
  else
    [ $landscape -lt 10 ] || continue; landscape=$((landscape + 1))
  fi
  copy "$f"
  for clip in "${f%.*}.MOV" "${f%.*}.mov"; do
    if [ -f "$clip" ]; then copy "$clip"; break; fi # a Live Photo's other half
  done
  if [ $portrait -ge 15 ] && [ $landscape -ge 10 ]; then break; fi
done < <(newest heic heif)

while IFS= read -r f; do copy "$f"; done < <(newest jpg jpeg png | head -10)
videos=0
while IFS= read -r f; do
  if [ $videos -ge 3 ]; then break; fi
  [ -e "$stage/$(basename "$f")" ] && continue
  [ "$(stat -f %z "$f")" -lt 104857600 ] || continue
  copy "$f"; videos=$((videos + 1))
done < <(newest mov mp4)

COPYFILE_DISABLE=1 tar --no-xattrs -cf "$out" -C "$stage" .
echo "HEIC portrait (or unknown): $portrait, landscape HEIC: $landscape, videos: $videos, files in all: $(find "$stage" -type f | wc -l | tr -d ' '), size: $(du -h "$out" | cut -f1)"
[ $((portrait + landscape)) -gt 0 ] || echo "No HEIC photos in $from; pick a folder with iPhone photos to test those."
