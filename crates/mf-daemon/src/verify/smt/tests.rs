use super::*;
use mf_air::v3_types::{
    Constraint,
    Dim::{Length, Literal, Scale},
    Length as Binder, Range,
};

fn width(width: i64) -> Scope {
    Scope {
        lengths: vec![Binder::Open(Some(Range {
            low: Literal(1),
            high: None,
        }))],
        constraints: vec![Constraint::Equal(
            Literal(width),
            Scale(8, Box::new(Length(0))),
        )],
    }
}

#[test]
fn a_witness_only_covers_the_original_ground_question() {
    let q = width(64);
    let witness = replay_reply(&q, b"sat ((d0 8))", 4096).unwrap();
    assert_eq!(witness.values(), &[8]);
    assert_eq!(witness.scope(), &q);
    assert_eq!(replay_widths(&q, &[9]).unwrap_err(), ReplayError::Law(0));
    assert_eq!(
        replay_widths(&width(65), &[8]).unwrap_err(),
        ReplayError::Law(0)
    );
}

#[test]
fn every_binder_and_guard_matters() {
    let mut q = width(64);
    for values in [&[][..], &[8, 8]] {
        assert_eq!(replay_widths(&q, values).unwrap_err(), ReplayError::Arity);
    }
    for n in [0, -1] {
        assert_eq!(replay_widths(&q, &[n]).unwrap_err(), ReplayError::Domain(0));
    }
    q.lengths.push(Binder::Open(Some(Range {
        low: Literal(0),
        high: Some(Length(0)),
    })));
    q.constraints.push(Constraint::Divisible(Length(1), 2));
    assert!(replay_widths(&q, &[8, 8]).is_ok());
    assert_eq!(
        replay_widths(&q, &[8, 10]).unwrap_err(),
        ReplayError::Domain(1)
    );
    assert_eq!(replay_widths(&q, &[8, 7]).unwrap_err(), ReplayError::Law(1));
}

#[test]
fn validate_before_evaluating_any_guard() {
    let mut q = width(64);
    q.constraints.push(Constraint::Divisible(Length(0), 0));
    assert!(matches!(
        replay_widths(&q, &[9]),
        Err(ReplayError::Invalid(_))
    ));
    let mut q = width(64);
    q.constraints.push(Constraint::Equal(Length(1), Literal(8)));
    assert!(matches!(
        replay_widths(&q, &[8]),
        Err(ReplayError::Invalid(_))
    ));
}

#[test]
fn no_solver_choice_for_a_runtime_producer() {
    let mut q = width(64);
    q.lengths[0] = Binder::Fresh(Range {
        low: Literal(1),
        high: None,
    });
    assert_eq!(
        replay_widths(&q, &[8]).unwrap_err(),
        ReplayError::Produced(0)
    );
}

#[test]
fn a_checked_evaluation_error_is_not_a_false_equation() {
    let mut q = width(64);
    q.constraints[0] = Constraint::Equal(Literal(64), Scale(i64::MAX, Box::new(Length(0))));
    assert!(matches!(
        replay_widths(&q, &[8]),
        Err(ReplayError::Invalid(_))
    ));
}

#[test]
fn compare_every_small_assignment_with_the_hand_list() {
    let q64 = width(64);
    let q65 = width(65);
    let mut pair = width(64);
    pair.lengths.push(Binder::Open(Some(Range {
        low: Literal(0),
        high: Some(Length(0)),
    })));
    pair.constraints.push(Constraint::Divisible(Length(1), 2));
    for d in 0..10 {
        assert_eq!(replay_widths(&q64, &[d]).is_ok(), d == 8);
        assert!(replay_widths(&q65, &[d]).is_err());
        for r in 0..11 {
            let expected = d == 8 && [0, 2, 4, 6, 8].contains(&r);
            assert_eq!(replay_widths(&pair, &[d, r]).is_ok(), expected, "{d}, {r}");
        }
    }
}

#[test]
fn unused_open_lengths_still_have_a_domain() {
    let mut q = width(64);
    q.lengths.push(Binder::Open(None));
    assert!(replay_widths(&q, &[8, 0]).is_ok());
    assert_eq!(
        replay_widths(&q, &[8, -1]).unwrap_err(),
        ReplayError::Domain(1)
    );
}

#[test]
fn read_all_values_in_the_requested_order() {
    let mut q = width(64);
    let m = replay_reply(&q, b"sat\n((d0 8))\n", 4096).unwrap();
    assert_eq!(m.values(), &[8]);
    assert_eq!(
        replay_reply(&q, b"sat\n((d0 9))", 4096).unwrap_err(),
        ReplayError::Law(0)
    );
    q.lengths.push(Binder::Open(None));
    let m = replay_reply(&q, b"sat\r\n((d0 8)\n (d1 0))\n", 4096).unwrap();
    assert_eq!(m.values(), &[8, 0]);
    for bad in [
        "((d0 8))",
        "((d0 8)(d0 0))",
        "((d1 0)(d0 8))",
        "((d0 8)(d2 0))",
    ] {
        assert_eq!(
            replay_reply(&q, format!("sat {bad}").as_bytes(), 4096).unwrap_err(),
            ReplayError::Malformed
        );
    }
}

#[test]
fn no_width_witness_from_a_status_core_or_damaged_reply() {
    let q = width(64);
    for bad in [
        "sat",
        "unsat",
        "unsat\n(site0 site1)",
        "unknown",
        "timeout",
        "sat ((d0 8)) unsat",
        "sat ((d0 8))\0",
        "sat ((d0 8) (d1 9))",
        "sat ((d0 +8))",
        "sat ((d0 08))",
        "sat ((d0 (- 8)))",
        "sat ((d0 9223372036854775808))",
        "sat ((d0 8)) (error)",
        "sat ((d08))",
        "sat ((d0 8) extra)",
        "sat ((d0 8 8))",
    ] {
        assert_eq!(
            replay_reply(&q, bad.as_bytes(), 4096).unwrap_err(),
            ReplayError::Malformed,
            "{bad:?}"
        );
    }
    let answer = b"sat ((d0 8))";
    for i in 0..answer.len() {
        assert_eq!(
            replay_reply(&q, &answer[..i], 4096).unwrap_err(),
            ReplayError::Malformed
        );
    }
    assert_eq!(
        replay_reply(&q, b"sat ((d0 \xff))", 4096).unwrap_err(),
        ReplayError::Malformed
    );
}

#[test]
fn a_missing_assignment_is_not_a_ground_check() {
    assert_eq!(
        replay_reply(&Scope::default(), b"sat ()", 4096).unwrap_err(),
        ReplayError::Malformed
    );
}

#[test]
fn read_no_extra_solver_expression_even_after_a_valid_prefix() {
    let q = width(64);
    let answer = b"sat ((d0 8))";
    for byte in 0..=u8::MAX {
        let mut raw = answer.to_vec();
        raw.push(byte);
        assert_eq!(
            replay_reply(&q, &raw, 4096).is_ok(),
            matches!(byte, b' ' | b'\t' | b'\r' | b'\n'),
            "byte {byte}"
        );
    }
}
