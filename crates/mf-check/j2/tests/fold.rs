//! The output kind `boolean` in the fold, next to the fold of J1.
use forge_decision_j2::{
    boolean::CHECK,
    gate::{Key, Receipt, Request, consume},
};
use serde_json::{Value as J, json};

fn key(revision: &str) -> Key {
    Key {
        pi: "p".into(),
        s: "s".into(),
        w: revision.into(),
    }
}
fn receipt(check: &str, status: &str, shared: &str, own: &str) -> Receipt {
    let (reason, scope, witness) = match status {
        "Pass" => ("exact", "exact", J::Null),
        "Fail" => ("exact", "exact", "w".into()),
        "Structural" => ("Structural(DTypeShapeMismatch)", "structural", "w".into()),
        _ => ("ReferenceInvalid", "none", J::Null),
    };
    Receipt {
        key: key("J2"),
        o: "flag".into(),
        check: check.into(),
        current: None,
        status: if status == "Structural" {
            "Fail"
        } else {
            status
        }
        .into(),
        reason: reason.into(),
        scope: scope.into(),
        witness_ref: witness,
        record: Some((shared.into(), vec![(check.into(), own.into())])),
        binding: None,
    }
}
fn flag(status: &str) -> Receipt {
    receipt(CHECK, status, "a", "b")
}
fn request(check: &str) -> Request {
    Request {
        key: key("J2"),
        o: "flag".into(),
        check: check.into(),
        scopes: vec!["exact".into()],
        group: vec![],
        committed: None,
    }
}
fn answer(rs: &[Receipt], check: &str, kind: &str) -> (&'static str, String) {
    let rs: Vec<_> = rs.iter().collect();
    let outputs = [("flag".into(), kind.into())];
    let (status, items) = consume(&rs, &[request(check)], &outputs);
    assert_eq!(status, items[0].vote.0);
    (status, items[0].vote.1.clone())
}
fn boolean(rs: &[Receipt]) -> (&'static str, String) {
    answer(rs, CHECK, "boolean")
}
fn is(status: &'static str, reason: &str) -> (&'static str, String) {
    (status, reason.into())
}
const MISS: &str = "MissingRequiredEvidence";
const TORN: &str = "ConflictingReceipts";
const POLICY: &str = "no calibrated policy for scope";

#[test]
fn each_delivery_has_its_named_answer() {
    assert_eq!(boolean(&[flag("Pass")]), is("Pass", "exact"));
    assert_eq!(boolean(&[flag("Fail")]), is("Fail", "exact"));
    assert_eq!(
        boolean(&[flag("Structural")]),
        is("Fail", "Structural(DTypeShapeMismatch)")
    );
    assert_eq!(
        boolean(&[flag("Inconclusive")]),
        is("Unknown", "ScopeInsufficient(ReferenceInvalid)")
    );
    // Dropped.
    assert_eq!(boolean(&[]), is("Unknown", MISS));
    // Delivered twice.
    assert_eq!(boolean(&[flag("Pass"), flag("Pass")]), is("Pass", "exact"));
    // Two answers from one snapshot, and two snapshots.
    assert_eq!(boolean(&[flag("Pass"), flag("Fail")]), is("Unknown", TORN));
    for other in [
        receipt(CHECK, "Pass", "other", "b"),
        receipt(CHECK, "Pass", "a", "other"),
    ] {
        assert_eq!(boolean(&[flag("Pass"), other]), is("Unknown", TORN));
    }
    // A receipt without its snapshot.
    let mut bare = flag("Pass");
    bare.record = None;
    assert_eq!(boolean(&[bare]), is("Unknown", MISS));
    // Another output, run or state never counts.
    let (mut output, mut run, mut old) = (flag("Pass"), flag("Pass"), flag("Pass"));
    output.o = "mask".into();
    run.key = key("J1");
    old.current = Some(false);
    for other in [output, run, old] {
        assert_eq!(boolean(&[other]), is("Unknown", MISS));
    }
}

#[test]
fn only_the_boolean_check_covers_a_boolean_output() {
    for check in ["tokens", "argmax", "topk", "AccuracyTarget", "bool@2"] {
        let rs = [receipt(check, "Pass", "a", "b")];
        assert_eq!(answer(&rs, check, "boolean"), is("Unknown", POLICY));
        // An unasked passing check does not replace the one that is missing.
        assert_eq!(boolean(&rs), is("Unknown", MISS));
    }
    for kind in ["discrete", "sampled", "continuous", "mask", ""] {
        assert_eq!(
            answer(&[flag("Pass")], CHECK, kind),
            is("Unknown", POLICY),
            "{kind}"
        );
    }
}

#[test]
fn a_boolean_output_without_its_check_keeps_the_group_open() {
    // The mask of another output passed. That says nothing about the flag.
    let mut mask = flag("Pass");
    mask.o = "mask".into();
    let mut asked = request(CHECK);
    asked.o = "mask".into();
    let outputs = ["mask", "flag"].map(|o| (o.to_string(), "boolean".to_string()));
    let (status, items) = consume(&[&mask], &[asked.clone()], &outputs);
    assert_eq!((status, items[0].vote.1.as_str()), ("Unknown", POLICY));
    let (status, items) = consume(&[&mask], &[asked, request(CHECK)], &outputs);
    assert_eq!(status, "Unknown");
    assert_eq!(items[0].vote, is("Pass", "exact"));
    assert_eq!(items[1].vote, is("Unknown", MISS));
}

#[test]
fn the_first_judge_never_counts_a_boolean_receipt() {
    for kind in ["boolean", "discrete", "sampled", "continuous"] {
        let r = flag("Pass");
        let (status, items) = forge_decision::gate::consume(
            &[&r],
            &[request(CHECK)],
            &[("flag".into(), kind.into())],
        );
        assert_eq!((status, items[0].vote.1.as_str()), ("Unknown", POLICY));
    }
}

#[test]
fn other_kinds_are_answered_like_the_first_judge() {
    for (check, kind) in [
        ("tokens", "discrete"),
        ("argmax", "discrete"),
        ("topk", "discrete"),
        ("coupled-replay", "sampled"),
        ("rejection-screen", "sampled"),
        ("tokens", "sampled"),
        ("AccuracyTarget", "continuous"),
        ("tokens", "unknown"),
    ] {
        for statuses in [
            &[][..],
            &["Pass"],
            &["Fail"],
            &["Structural"],
            &["Inconclusive"],
            &["Pass", "Pass"],
            &["Pass", "Fail"],
            &["Pass", "Structural"],
        ] {
            let rs: Vec<_> = statuses
                .iter()
                .map(|s| receipt(check, s, "a", "b"))
                .collect();
            let refs: Vec<_> = rs.iter().collect();
            let outputs = [("flag".to_string(), kind.to_string())];
            let (status, items) = forge_decision::gate::consume(&refs, &[request(check)], &outputs);
            assert_eq!(
                answer(&rs, check, kind),
                (status, items[0].vote.1.clone()),
                "{check} {kind} {}",
                json!(statuses)
            );
        }
    }
}
