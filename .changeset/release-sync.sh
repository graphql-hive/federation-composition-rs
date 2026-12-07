#!/bin/sh
# Run by `knope document-change` (knope.toml) after it writes a change file. Adapted from
# graphql-hive/router's script: a change to a package is also a patch change of every knope
# package that depends on it, so that the npm packages (versioned by federation-composition-wasm)
# are released with every change of the crate federation-composition they bundle. Unlike router,
# it cascades into unpublished crates too (federation-composition-wasm is publish = false), as
# long as they are packages in knope.toml.
set -e

CHANGESET_DIR=".changeset"

# "package:file" for each package named in a change file.
get_pkg_file_pairs() {
    grep -rE "^[^:]+: (patch|minor|major)" "$CHANGESET_DIR"/*.md 2>/dev/null | \
    sed 's/\.md:/.md|/' | sed 's/:.*//' | awk -F'|' '{print $2":"$1}'
}

echo "Cascading changes to dependent packages..."

METADATA=$(cargo metadata --format-version 1 --no-deps)

while true; do
    NEW_CHANGE_FOUND=false

    for PAIR in $(get_pkg_file_pairs); do
        PKG=$(echo "$PAIR" | cut -d: -f1)
        FILE=$(echo "$PAIR" | cut -d: -f2)

        DEPENDENTS=$(echo "$METADATA" | jq -r ".packages[] |
            select(any(.dependencies[]; .name == \"$PKG\")) |
            .name")

        for DEP in $DEPENDENTS; do
            # Only packages that knope releases.
            grep -q "^\[packages\.$DEP\]" knope.toml || continue
            if ! grep -qE "^$DEP:" "$FILE"; then
                echo "In $FILE: $DEP depends on $PKG. Adding..."
                # Before the closing --- of the front matter (portable: no sed -i).
                awk -v dep="$DEP" 'NR > 1 && !done && /^---$/ { print dep ": patch"; done = 1 } { print }' \
                    "$FILE" > "$FILE.tmp" && mv "$FILE.tmp" "$FILE"
                NEW_CHANGE_FOUND=true
            fi
        done
    done

    [ "$NEW_CHANGE_FOUND" = false ] && break
done

echo "All change files are consistent."
