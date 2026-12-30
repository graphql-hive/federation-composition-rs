//! `@cacheTag` is part of federation v2.12+ only. Its composition is tested in `tests/cache_tag.rs`.

use crate::shared::*;

#[test]
fn cache_tag_is_unknown_before_v2_12() {
    assert_errors_contain(
        compose_services(&[users_subgraph("v2.11", "", r#""@key", "@cacheTag""#, "")], None),
        &[ErrorMatcher::new()
            .message_containing(r#"[users] Cannot import unknown element "@cacheTag"."#)
            .code("INVALID_LINK_DIRECTIVE_USAGE")],
    );
}
