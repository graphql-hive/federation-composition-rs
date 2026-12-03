#!/usr/bin/env bash
# Publishes packed npm package tarballs, in the order given: the publish step of
# .github/workflows/npm-publish.yml, and of the end-to-end test (e2e/), which runs it against a
# local registry.
#
#   .github/scripts/npm-publish.sh package-a-1.2.3.tgz package-b-1.2.3.tgz ...
#
# The name and version come from each tarball's package.json. A version that is already on the
# registry is skipped, so a rerun is not an error. A prerelease version goes to the "next"
# dist-tag, any other to "latest", unless NPM_DIST_TAG names the dist-tag (the pull request
# alphas: "alpha"). npm's own configuration picks the registry, credentials and provenance
# (npm_config_registry, npm_config_provenance...).
set -euo pipefail

for tarball in "$@"; do
  read -r name version < <(tar -xzOf "$tarball" package/package.json \
    | node -e 'const p = JSON.parse(require("fs").readFileSync(0, "utf8")); console.log(p.name, p.version)')

  if npm view "$name@$version" version > /dev/null 2>&1; then
    echo "::notice::$name@$version is already published; skipping"
    continue
  fi
  if [ -n "${NPM_DIST_TAG:-}" ]; then
    dist="$NPM_DIST_TAG"
  elif [[ "$version" == *-* ]]; then
    dist=next
  else
    dist=latest
  fi
  echo "publishing $name@$version (dist-tag $dist)"
  npm publish "$tarball" --access public --tag "$dist"
done
