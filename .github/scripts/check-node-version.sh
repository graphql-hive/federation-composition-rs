#!/usr/bin/env bash
# Checks that the "engines.node" of every package.json of the repository is ">=<major>", the
# major version in .node-version: CI and every tool take Node from .node-version, and
# package.json files cannot read it.
set -euo pipefail
cd "$(dirname "$0")/../.."

major=$(tr -d '[:space:]v' < .node-version | cut -d. -f1)
status=0
while IFS= read -r file; do
  engines=$(jq -r '.engines.node // empty' "$file")
  [ -z "$engines" ] && continue
  if [ "$engines" != ">=$major" ]; then
    echo "::error file=$file::engines.node is \"$engines\", expected \">=$major\" (.node-version)"
    status=1
  fi
done < <(git ls-files '*package.json' ':!:**/node_modules/**')
[ "$status" = 0 ] && echo "engines.node matches .node-version (>=$major)"
exit "$status"
