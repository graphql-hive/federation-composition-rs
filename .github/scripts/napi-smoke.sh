#!/usr/bin/env bash
# Installs the packed @graphql-hive/federation-composition-napi tarballs on their own, in an empty
# project, as a user installs them, and runs the package's smoke test (by package name, through
# "exports"). The directory holds the main package's tarball and the platform packages' tarballs;
# the platform package is installed from its tarball because it is not on npm yet.
#
#   .github/scripts/napi-smoke.sh path/to/tarballs
set -euo pipefail

pack="$(cd "$1" && pwd)"
repo="$(cd "$(dirname "$0")/../.." && pwd)"
dir="$(mktemp -d)"
trap 'rm -rf "$dir"' EXIT

main=$(ls "$pack"/graphql-hive-federation-composition-napi-[0-9]*.tgz)
case "$(uname -s)-$(uname -m)" in
  Linux-x86_64) platform=linux-x64-gnu ;;
  Linux-aarch64) platform=linux-arm64-gnu ;;
  Darwin-arm64) platform=darwin-arm64 ;;
  *) echo "no platform package for $(uname -s)-$(uname -m)" >&2; exit 1 ;;
esac
binary=$(ls "$pack"/graphql-hive-federation-composition-napi-"$platform"-[0-9]*.tgz)

cp "$repo/packages/federation-composition-napi/test/smoke.test.mts" "$dir/"
cd "$dir"
echo '{ "name": "smoke", "private": true, "type": "module" }' > package.json
# --omit=optional: the main package's optionalDependencies point at the release version, which
# is not on npm yet; the platform package comes from its tarball instead.
npm install --no-audit --no-fund --no-package-lock --omit=optional "$binary" "$main"
echo "node $(node --version), $platform"
node --test smoke.test.mts
