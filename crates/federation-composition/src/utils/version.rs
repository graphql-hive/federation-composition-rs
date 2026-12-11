//! Port of `src/utils/version.ts`.

use crate::specifications::federation::FederationVersion;

/// `satisfiesVersionRange(version, range)` where `range` is `"<op> vX.Y"` with `<op>` one of
/// `<`, `>=`, `>`.
pub fn satisfies_version_range(version: FederationVersion, range: &str) -> bool {
    let (sign, ver) = range.split_once(' ').unwrap_or((range, ""));
    let version_in_range = parse_major_minor(ver);
    let detected_version = version.major_minor();

    if sign == "<" {
        return detected_version < version_in_range;
    }

    if sign == ">" {
        return detected_version > version_in_range;
    }

    detected_version >= version_in_range
}

/// `"vX.Y"` as `(X, Y)`. The ranges are literals of this crate.
fn parse_major_minor(version: &str) -> (u32, u32) {
    let version = version.strip_prefix('v').unwrap_or(version);
    let (major, minor) = version.split_once('.').unwrap_or((version, "0"));
    (
        major.parse().expect("version range major"),
        minor.parse().expect("version range minor"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_minor_numerically() {
        assert!(satisfies_version_range(FederationVersion::V2_10, ">= v2.8"));
        assert!(satisfies_version_range(FederationVersion::V2_12, ">= v2.3"));
        assert!(!satisfies_version_range(FederationVersion::V2_10, "< v2.3"));
        assert!(satisfies_version_range(FederationVersion::V2_2, "< v2.3"));
        assert!(satisfies_version_range(FederationVersion::V2_0, "> v1.0"));
        assert!(!satisfies_version_range(FederationVersion::V1_0, "> v1.0"));
        assert!(satisfies_version_range(FederationVersion::V2_7, ">= v2.7"));
    }
}
