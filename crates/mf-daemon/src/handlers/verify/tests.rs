use super::*;
use crate::mf_verify::smt::{
    Op, Pipeline, Purpose, Relation, RepairClass, Site, SiteKind, Test, check_lengths,
    check_widths, vacuity,
};
use mf_air::v3_types::{Constraint, Dim, Length, Scope};
use std::time::Duration;

fn limits() -> SearchLimits {
    SearchLimits {
        deadline: Instant::now() + Duration::from_secs(60),
        command_bytes: 4096,
        enumeration_points: 1_000_000,
    }
}

fn length(last: Option<i64>) -> Pipeline {
    Pipeline {
        first: 2,
        last,
        step: 2,
        ops: vec![Op::Exact(2)],
    }
}

#[test]
fn strict_counts_legal_lengths_including_the_last_one() {
    // One million even values. The odd upper endpoint is not a legal input.
    let p = length(Some(2_000_001));
    let q = check_lengths(&p).unwrap();
    let mut calls = 0;
    let report = search(&q, Preset::Strict, limits(), |engine, _, _| {
        assert_eq!(engine, Engine::Z3);
        calls += 1;
        Ok(b"unsat".to_vec())
    });
    assert_eq!(calls, 1);
    assert_eq!(report.outcome(), SearchOutcome::SameDecision);
    assert_eq!(
        report.second(),
        Some((
            SecondCheck::Enumeration,
            &Ok(Answer::Unsat(Purpose::LengthViolation, vec![]))
        ))
    );
    assert!(report.independent_check());
}

#[test]
fn enumeration_finds_the_last_failure_without_overflow() {
    let p = Pipeline {
        first: i64::MAX - 1,
        last: Some(i64::MAX),
        step: 1,
        ops: vec![Op::Exact(2)],
    };
    let q = check_lengths(&p).unwrap();
    let report = search(
        &q,
        Preset::Strict,
        limits(),
        |_, _, _| Ok(b"unsat".to_vec()),
    );
    assert_eq!(report.outcome(), SearchOutcome::SolverDisagreement);
    assert!(report.alert().unwrap().contains("disagree"));
    assert!(!report.independent_check());
    assert!(matches!(report.primary(), Ok(Answer::Unsat(..))));
    assert_eq!(
        report.second(),
        Some((
            SecondCheck::Enumeration,
            &Ok(Answer::Candidate(Purpose::LengthViolation, vec![i64::MAX]))
        ))
    );
}

#[test]
fn large_and_open_domains_use_a_fresh_cvc5_question() {
    for end in [Some(2_000_002), Some(i64::MAX), None] {
        let p = length(end);
        let q = check_lengths(&p).unwrap();
        let mut engines = Vec::new();
        let report = search(&q, Preset::Strict, limits(), |engine, commands, _| {
            engines.push(engine);
            assert_eq!(commands.check, q.commands(engine, 4096).unwrap().check);
            Ok(b"unsat".to_vec())
        });
        assert_eq!(engines, [Engine::Z3, Engine::Cvc5]);
        assert_eq!(report.second().unwrap().0, SecondCheck::Cvc5);
        assert!(report.independent_check());
    }
}

#[test]
fn strict_width_check_uses_the_core_and_all_hard_laws() {
    let scope = Scope {
        lengths: vec![Length::Open(None)],
        constraints: vec![
            Constraint::Divisible(Dim::Length(0), 2),
            Constraint::Equal(Dim::Length(0), Dim::Literal(3)),
            Constraint::Equal(Dim::Length(0), Dim::Literal(4)),
        ],
    };
    let sites = [0, 1].map(|block| Site {
        block,
        kind: SiteKind::Edge,
        cost: 1,
        repair: RepairClass::Architecture,
        count: 1,
    });
    let q = check_widths(&scope, &sites).unwrap();
    let report = search(&q, Preset::Strict, limits(), |engine, commands, _| {
        assert!(commands.check.contains("(mod d0 2)"));
        assert!(commands.check.contains(":named s0"));
        assert_eq!(commands.check.contains(":named s1"), engine == Engine::Z3);
        Ok(b"unsat (s0)".to_vec())
    });
    assert_eq!(report.second().unwrap().0, SecondCheck::Core);
    assert!(report.independent_check());
    let wrong = search(&q, Preset::Strict, limits(), |engine, _, _| {
        Ok(if engine == Engine::Z3 {
            b"unsat (s0)".to_vec()
        } else {
            b"unsat (s1)".to_vec()
        })
    });
    assert_eq!(
        wrong.outcome(),
        SearchOutcome::Inconclusive(&SearchIssue::Replay(ReplayError::Core))
    );
    assert!(!wrong.independent_check());
}

#[test]
fn a_second_stop_or_bad_model_is_neither_agreement_nor_conflict() {
    let p = length(None);
    let q = check_lengths(&p).unwrap();
    for (second, expected) in [
        (Ok(b"unknown".to_vec()), SearchIssue::SolverUnknown),
        (Err(SearchIssue::Timeout), SearchIssue::Timeout),
        (Err(SearchIssue::Unavailable), SearchIssue::Unavailable),
        (
            Err(SearchIssue::Budget(Meter::MemoryBytes)),
            SearchIssue::Budget(Meter::MemoryBytes),
        ),
        (
            Ok(b"sat ((d0 2))".to_vec()),
            SearchIssue::Replay(ReplayError::NotWitness),
        ),
        (
            Ok(b"unsat extra".to_vec()),
            SearchIssue::Replay(ReplayError::Malformed),
        ),
    ] {
        let mut second = Some(second);
        let report = search(&q, Preset::Strict, limits(), |engine, _, _| match engine {
            Engine::Z3 => Ok(b"unsat".to_vec()),
            Engine::Cvc5 => second.take().unwrap(),
        });
        assert!(matches!(report.primary(), Ok(Answer::Unsat(..))));
        assert_eq!(report.outcome(), SearchOutcome::Inconclusive(&expected));
        assert!(!report.independent_check());
        assert!(report.alert().is_none());
    }
}

#[test]
fn keep_both_opposing_decisions_and_alert_in_either_order() {
    let p = Pipeline {
        first: 1,
        step: 1,
        ..length(None)
    };
    let q = check_lengths(&p).unwrap();
    for sat in [Engine::Z3, Engine::Cvc5] {
        let report = search(&q, Preset::Strict, limits(), |engine, _, _| {
            Ok(if sat == engine {
                b"sat ((d0 3))".to_vec()
            } else {
                b"unsat".to_vec()
            })
        });
        assert_eq!(report.outcome(), SearchOutcome::SolverDisagreement);
        assert!(report.alert().is_some());
        assert!(!report.independent_check());
        assert_eq!(
            matches!(report.primary(), Ok(Answer::Candidate(..))),
            sat == Engine::Z3
        );
        assert_eq!(
            matches!(report.second().unwrap().1, Ok(Answer::Candidate(..))),
            sat == Engine::Cvc5
        );
    }
    let different = search(&q, Preset::Strict, limits(), |engine, _, _| {
        Ok(if engine == Engine::Z3 {
            b"sat ((d0 3))".to_vec()
        } else {
            b"sat ((d0 5))".to_vec()
        })
    });
    assert!(different.independent_check());
    assert!(different.alert().is_none());
}

#[test]
fn an_exhausted_budget_cannot_finish_a_required_check() {
    let p = length(Some(10));
    let q = check_lengths(&p).unwrap();
    let mut budget = limits();
    budget.enumeration_points = 4;
    let report = search(&q, Preset::Strict, budget, |_, _, _| Ok(b"unsat".to_vec()));
    assert_eq!(
        report.outcome(),
        SearchOutcome::Inconclusive(&SearchIssue::Budget(Meter::Fuel))
    );
    assert!(!report.independent_check());
    budget.deadline = Instant::now();
    let expired = search(&q, Preset::Strict, budget, |_, _, _| panic!());
    assert_eq!(
        expired.outcome(),
        SearchOutcome::Inconclusive(&SearchIssue::Timeout)
    );
    budget = limits();
    budget.command_bytes = 1;
    let short = search(&q, Preset::Strict, budget, |_, _, _| panic!());
    assert_eq!(
        short.outcome(),
        SearchOutcome::Inconclusive(&SearchIssue::Replay(ReplayError::Budget))
    );
}

#[test]
fn never_dispatch_after_an_incomplete_primary_or_promote_a_single_answer() {
    let p = length(None);
    let q = check_lengths(&p).unwrap();
    for preset in [Preset::Strict, Preset::Balanced, Preset::Frontier] {
        let report = search(&q, preset, limits(), |engine, _, _| {
            assert_eq!(engine, Engine::Z3);
            Ok(b"unknown".to_vec())
        });
        assert_eq!(
            report.outcome(),
            SearchOutcome::Inconclusive(&SearchIssue::SolverUnknown)
        );
        assert!(report.second().is_none());
    }
    for preset in [Preset::Balanced, Preset::Frontier] {
        let report = search(&q, preset, limits(), |engine, _, _| {
            assert_eq!(engine, Engine::Z3);
            Ok(b"unsat".to_vec())
        });
        assert_eq!(report.outcome(), SearchOutcome::SingleDecision);
        assert!(!report.independent_check());
    }
}

#[test]
fn replay_the_second_contract_witness_on_the_original_clause() {
    let relation = Relation {
        inputs: vec![Some((1, 2))],
        outputs: vec![Some((1, 2))],
        pre: vec![],
        assumptions: vec![],
        post: vec![Test::Equal(Dim::Length(0), Dim::Length(1))],
    };
    let [_, pair, _] = vacuity(&relation).unwrap();
    let report = search(&pair, Preset::Strict, limits(), |engine, _, _| {
        Ok(if engine == Engine::Z3 {
            b"sat ((d0 1)(d1 1))".to_vec()
        } else {
            b"sat ((d0 2)(d1 1))".to_vec()
        })
    });
    assert_eq!(
        report.outcome(),
        SearchOutcome::Inconclusive(&SearchIssue::Replay(ReplayError::NotWitness))
    );
}

#[test]
fn check_cost_and_width_candidates_against_the_full_question() {
    use crate::mf_verify::smt::{CostBound, check_cost_bound};
    let cost = CostBound {
        domain: Scope {
            lengths: vec![Length::Open(None)],
            constraints: vec![Constraint::Divisible(Dim::Length(0), 2)],
        },
        owners: vec![0],
        charges: vec![(0, Dim::Length(0))],
        bound: 3,
    };
    let width = check_widths(&cost.domain, &[]).unwrap();
    let bound = check_cost_bound(&cost).unwrap();
    for q in [&width, &bound] {
        let report = search(q, Preset::Strict, limits(), |engine, _, _| {
            Ok(match engine {
                Engine::Z3 => b"sat ((d0 4))".to_vec(),
                Engine::Cvc5 => b"sat ((d0 6))".to_vec(),
            })
        });
        assert!(std::ptr::eq(report.question(), q));
        assert_eq!(report.second().unwrap().0, SecondCheck::Cvc5);
        assert!(report.independent_check());
    }
    let bad = search(&bound, Preset::Strict, limits(), |engine, _, _| {
        Ok(match engine {
            Engine::Z3 => b"sat ((d0 4))".to_vec(),
            Engine::Cvc5 => b"sat ((d0 2))".to_vec(),
        })
    });
    assert_eq!(
        bad.outcome(),
        SearchOutcome::Inconclusive(&SearchIssue::Replay(ReplayError::NotWitness))
    );
}
