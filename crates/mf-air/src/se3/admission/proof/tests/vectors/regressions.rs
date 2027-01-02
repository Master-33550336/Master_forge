use super::*;
#[test]
fn cache_earlier_requires_its_cached_subject() {
    let mut c = Case::new();
    c.insert("id", "cache-earlier");
    c.insert("cache", "verified");
    c.insert("subject", "no-such-cached-subject");
    c.insert("test", "cache");
    assert!(std::panic::catch_unwind(|| evaluate(&c, &Cases::new())).is_err());
}
#[test]
fn fixed_body_row_uses_declared_yields() {
    let mut c = Case::new();
    c.insert("id", "fixed-body-row");
    c.insert("test", "definition");
    c.insert("signature", r#"["data","data"]"#);
    c.insert("yields", r#"["data","data"]"#);
    c.insert("bad", "body row");
    assert_ne!(evaluate(&c, &Cases::new()), "PortMismatch/count");
}
#[test]
fn changed_published_view_uses_the_given_step() {
    let mut c = Case::new();
    c.insert("id", "rng_split-changed");
    c.insert("test", "definition");
    c.insert("base", "core.key/rng_split@1");
    c.insert("rename", "true");
    c.insert("reuse", "false");
    c.insert("step", r#"["int",1]"#);
    c.insert("children", "1");
    c.insert("opened_shape", "[2]");
    assert_ne!(evaluate(&c, &Cases::new()), "DefinitionInvalid/rule");
}
