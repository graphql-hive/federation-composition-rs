#!/usr/bin/env bash
# Installs a packed @graphql-hive/federation-composition-wasm tarball on its own, in an empty project, and
# runs the package's smoke test (by package name, through "exports"; it also require()s it).
#
#   .github/scripts/npm-smoke.sh path/to/graphql-hive-federation-composition-wasm-X.Y.Z.tgz
set -euo pipefail

tarball="$(cd "$(dirname "$1")" && pwd)/$(basename "$1")"
repo="$(cd "$(dirname "$0")/../.." && pwd)"
dir="$(mktemp -d)"
trap 'rm -rf "$dir"' EXIT

cp "$repo/packages/federation-composition-wasm/test/smoke.test.mts" "$dir/"
cd "$dir"
echo '{ "name": "smoke", "private": true, "type": "module" }' > package.json
npm install --no-audit --no-fund --no-package-lock "$tarball"
echo "node $(node --version)"
node --test smoke.test.mts
