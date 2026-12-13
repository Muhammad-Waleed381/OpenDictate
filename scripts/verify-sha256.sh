#!/usr/bin/env bash
# Checks a downloaded file against .github/checksums.txt.
#
# Usage: scripts/verify-sha256.sh <downloaded file> <published file name>
#
# The published name is the key in the checksums file (the asset name in its
# GitHub release); the downloaded file may be saved under any name. A name
# with no entry is refused: every binary the build uses must be listed.
# CHECKSUMS_FILE overrides the list (for tests).
set -euo pipefail

if [ "$#" -ne 2 ]; then
  echo "usage: $0 <downloaded file> <published file name>" >&2
  exit 2
fi
file=$1
name=$2
list=${CHECKSUMS_FILE:-"$(cd "$(dirname "$0")/.." && pwd)/.github/checksums.txt"}

expected=$(awk -v n="$name" '$1 !~ /^#/ && NF == 2 && $2 == n { print tolower($1); exit }' "$list")
if [ -z "$expected" ]; then
  echo "No SHA-256 for $name in $list. Add it from the release's published digest." >&2
  exit 1
fi

# Hashes stdin: given a path with a backslash (a Windows runner's
# D:\a\_temp), sha256sum escapes its output and puts "\" before the hash.
if command -v sha256sum >/dev/null 2>&1; then
  actual=$(sha256sum < "$file" | awk '{ print tolower($1) }')
else
  actual=$(shasum -a 256 < "$file" | awk '{ print tolower($1) }')
fi

if [ "$actual" != "$expected" ]; then
  echo "SHA-256 mismatch for $name: expected $expected, got $actual" >&2
  exit 1
fi
echo "SHA-256 OK: $name"
