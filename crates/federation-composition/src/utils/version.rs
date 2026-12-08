//! Port of `src/utils/version.ts`.

use crate::specifications::federation::FederationVersion;

/// `satisfiesVersionRange(version, range)` where `range` is `"<op> vX.Y"` with `<op>` one of
/// `<`, `>=`, `>`.
/// NOTE(port): the TS compares with `parseFloat`, which orders `v2.10` before `v2.9`. Comparing
/// the enum gives the same result for every version upstream knows and the right one after.
pub fn satisfies_version_range(version: FederationVersion, range: &str) -> bool {
    let (sign, ver) = range.split_once(' ').unwrap_or((range, ""));
    let version_in_range: FederationVersion = ver.parse().expect("ranges name known versions");
    let detected_version = version;

    if sign == "<" {
        return detected_version < version_in_range;
    }

    if sign == ">" {
        return detected_version > version_in_range;
    }

    detected_version >= version_in_range
}
