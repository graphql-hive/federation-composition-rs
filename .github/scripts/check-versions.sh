#!/usr/bin/env bash
# Checks that every crate and npm package of the repository has the one version of
# [workspace.package] in the root Cargo.toml, which knope bumps for all of them (knope.toml): each
# workspace crate, the workspace dependencies on hive-federation-composition and hive-connectors, every
# packages/*/package.json, and that knope.toml lists each of those package.json files.
set -euo pipefail
cd "$(dirname "$0")/../.."

expected=$(sed -n '/^\[workspace.package\]/,/^\[/ s/^version = "\(.*\)"/\1/p' Cargo.toml)
status=0
fail() { echo "::error::$1"; status=1; }

[ -n "$expected" ] || fail "Cargo.toml has no [workspace.package] version"

while IFS=$'\t' read -r name v; do
  [ "$v" = "$expected" ] || fail "crate $name is $v, not $expected: use version.workspace = true"
done < <(cargo metadata --format-version 1 --no-deps | jq -r '.packages[] | [.name, .version] | @tsv')

for name in hive-federation-composition hive-connectors; do
  dep=$(awk -F'"' -v name="$name" '$1 == name " = { version = " { print $2 }' Cargo.toml)
  [ "$dep" = "$expected" ] || fail "the workspace dependency $name is \"$dep\", not \"$expected\""
done

for file in packages/*/package.json; do
  v=$(jq -r .version "$file")
  [ "$v" = "$expected" ] || fail "$file is $v, not $expected"
  grep -qF "\"$file\"" knope.toml || fail "$file is not in the versioned_files of knope.toml"
done

[ "$status" = 0 ] && echo "every crate and npm package is at $expected"
exit "$status"
