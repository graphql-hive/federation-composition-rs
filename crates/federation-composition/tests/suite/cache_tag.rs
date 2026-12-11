//! `@cacheTag` (federation v2.12+) cannot be composed yet and fails the composition.

use crate::shared::*;

#[test]
fn cache_tag_is_not_supported() {
    assert_errors_contain(
        compose_services(
            &[users_subgraph(
                "v2.12",
                "",
                r#""@key", "@cacheTag""#,
                r#"@cacheTag(format: "user-{$key.id}")"#,
            )],
            None,
        ),
        &[ErrorMatcher::new()
            .message_containing("[users] @cacheTag is not yet supported.")
            .code("UNSUPPORTED_FEATURE")],
    );

    // The namespaced form, without an import.
    assert_errors_contain(
        compose_services(
            &[users_subgraph(
                "v2.12",
                "",
                r#""@key""#,
                r#"@federation__cacheTag(format: "user")"#,
            )],
            None,
        ),
        &[ErrorMatcher::new()
            .message_containing("[users] @cacheTag is not yet supported.")
            .code("UNSUPPORTED_FEATURE")],
    );
}

#[test]
fn cache_tag_is_unknown_before_v2_12() {
    assert_errors_contain(
        compose_services(&[users_subgraph("v2.11", "", r#""@key", "@cacheTag""#, "")], None),
        &[ErrorMatcher::new()
            .message_containing(r#"[users] Cannot import unknown element "@cacheTag"."#)
            .code("INVALID_LINK_DIRECTIVE_USAGE")],
    );
}
