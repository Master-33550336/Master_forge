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
        reply_bytes: 4096,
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
        (Ok(b"unknown".to_vec()), SearchIssue::SolverUnknown(None)),
        (
            Ok(b"unknown (:reason-unknown timeout)".to_vec()),
            SearchIssue::Timeout,
        ),
        (
            Ok(b"unknown (:reason-unknown incomplete)".to_vec()),
            SearchIssue::SolverUnknown(Some("incomplete".into())),
        ),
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
            SearchOutcome::Inconclusive(&SearchIssue::SolverUnknown(None))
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

fn one_site() -> (Scope, [Site; 1]) {
    let scope = Scope {
        lengths: vec![open(3)],
        constraints: vec![Constraint::Equal(Dim::Length(0), Dim::Literal(1))],
    };
    let sites = [Site {
        block: 0,
        kind: SiteKind::Config,
        cost: 1,
        repair: RepairClass::Architecture,
        count: 1,
    }];
    (scope, sites)
}

#[test]
fn a_disagreement_stops_core_checks_before_the_first_probe() {
    let (scope, sites) = one_site();
    let q = check_widths(&scope, &sites).unwrap();
    let mut report = search(&q, Preset::Strict, limits(), |engine, _, _| {
        Ok(match engine {
            Engine::Z3 => b"unsat (s0)".to_vec(),
            Engine::Cvc5 => b"sat ((d0 1))".to_vec(),
        })
    });
    assert_eq!(report.outcome(), SearchOutcome::SolverDisagreement);
    let mut replies = [b"unsat (s0)".as_slice(), b"sat ((d0 2))"].into_iter();
    let core = report.minimal_core(2, limits(), 3.., |_, _, calls, _| {
        Ok(output(calls, replies.next().unwrap()))
    });
    assert!(core.is_err(), "{core:?}");
    assert_eq!(replies.len(), 2);
    assert_eq!(report.outcome(), SearchOutcome::SolverDisagreement);
    assert!(report.alert().is_some());
}

#[test]
fn the_question_and_attempt_must_match_the_supervised_output() {
    let (scope, sites) = one_site();
    let q = check_widths(&scope, &sites).unwrap();
    for change_input in [true, false] {
        let report = super::search(
            &q,
            Preset::Balanced,
            limits(),
            [9].into_iter(),
            |_, _, calls, _| {
                let mut wrong = calls.clone();
                if change_input {
                    wrong[0].artifact = Some(vec![7; 32]);
                } else {
                    wrong[0].attempt = Some(8);
                }
                Ok(output(&wrong, b"unsat (s0)"))
            },
        );
        assert_eq!(report.primary(), &Err(SearchIssue::WrongReply));
    }
}

#[test]
fn a_repeated_or_wrong_probe_never_makes_a_core() {
    let (scope, sites) = pins();
    let q = check_widths(&scope, &sites).unwrap();
    for wrong_question in [false, true] {
        let mut report = search(&q, Preset::Balanced, limits(), |_, _, _| {
            Ok(b"unsat (s0 s1)".to_vec())
        });
        let result = report.minimal_core(3, limits(), 3.., |_, _, calls, _| {
            let mut wrong = calls.clone();
            if wrong_question {
                wrong[0].artifact = Some(vec![0; 32]);
            } else {
                wrong[0].attempt = Some(1);
            }
            Ok(output(&wrong, b"unsat (s0 s1)"))
        });
        assert_eq!(result, Err(SearchIssue::WrongReply));
    }
    let mut report = search(&q, Preset::Balanced, limits(), |_, _, _| {
        Ok(b"unsat (s0 s1)".to_vec())
    });
    assert_eq!(
        report.minimal_core(1, limits(), [1].into_iter(), |_, _, _, _| panic!()),
        Err(SearchIssue::WrongReply)
    );
    let got = report.minimal_core(3, limits(), [3, 3].into_iter(), |_, _, calls, _| {
        Ok(output(calls, b"unsat (s0 s1)"))
    });
    assert_eq!(got, Err(SearchIssue::WrongReply));
}

#[test]
fn keep_the_cause_when_core_checks_stop() {
    let (scope, sites) = pins();
    let q = check_widths(&scope, &sites).unwrap();
    for (stop, reason) in [
        ("unknown", SearchIssue::SolverUnknown(None)),
        ("unknown (:reason-unknown timeout)", SearchIssue::Timeout),
        (
            "unknown (:reason-unknown \"timeout\")",
            SearchIssue::Timeout,
        ),
        (
            "unknown (:reason-unknown incomplete)",
            SearchIssue::SolverUnknown(Some("incomplete".into())),
        ),
        (
            "unknown (:reason-unknown memout)",
            SearchIssue::SolverBudget("memout".into()),
        ),
        (
            "unknown (:reason-unknown resourceout)",
            SearchIssue::SolverBudget("resourceout".into()),
        ),
    ] {
        let mut report = search(&q, Preset::Balanced, limits(), |_, _, _| {
            Ok(b"unsat (s0 s1)".to_vec())
        });
        let mut replies = [b"unsat (s0 s1)".as_slice(), stop.as_bytes()].into_iter();
        let core = report
            .minimal_core(2, limits(), 3.., |_, _, calls, _| {
                Ok(output(calls, replies.next().unwrap()))
            })
            .unwrap();
        assert!(!core.minimal);
        assert_eq!(core.stopped.as_ref(), Some(&reason));
        let first = report.minimal_core(1, limits(), 5.., |_, _, calls, _| {
            Ok(output(calls, stop.as_bytes()))
        });
        assert_eq!(first, Err(reason));
    }
}

#[test]
fn an_oversized_answer_cannot_start_or_finish_a_core_check() {
    let (scope, sites) = pins();
    let q = check_widths(&scope, &sites).unwrap();
    let mut budget = limits();
    budget.reply_bytes = b"unsat (s0 s1)".len();
    let mut report = search(&q, Preset::Balanced, budget, |_, _, _| {
        Ok(b"unsat (s0 s1)".to_vec())
    });
    let got = report.minimal_core(1, budget, 3.., |_, _, calls, _| {
        Ok(output(calls, b"unsat (s0 s1) "))
    });
    assert_eq!(got, Err(SearchIssue::Budget(Meter::OutputBytes)));
    let bad = search(&q, Preset::Balanced, budget, |_, _, _| {
        Ok(b"unsat (s0 s1) ".to_vec())
    });
    assert_eq!(bad.primary(), &Err(SearchIssue::Budget(Meter::OutputBytes)));
}

fn open(n: i64) -> Length {
    Length::Open(Some(mf_air::v3_types::Range {
        low: Dim::Literal(1),
        high: Some(Dim::Literal(n)),
    }))
}
fn pins() -> (Scope, Vec<Site>) {
    let scope = Scope {
        lengths: vec![open(4)],
        constraints: vec![
            Constraint::Divisible(Dim::Length(0), 2),
            Constraint::Equal(Dim::Length(0), Dim::Literal(2)),
            Constraint::Equal(Dim::Length(0), Dim::Literal(4)),
            Constraint::Equal(Dim::Length(0), Dim::Literal(4)),
        ],
    };
    let sites = (0..3)
        .map(|block| Site {
            block,
            kind: SiteKind::Config,
            cost: 1,
            repair: RepairClass::Architecture,
            count: 1,
        })
        .collect();
    (scope, sites)
}
#[test]
fn deletion_rechecks_just_the_core_against_the_laws() {
    let (scope, sites) = pins();
    let q = check_widths(&scope, &sites).unwrap();
    let until = Instant::now() + Duration::from_secs(5);
    let raw = b"unsat (s0 s1 s2)";
    let probe = |script: &Commands, _: Instant| {
        let s = &script.check;
        assert!(s.contains("(mod d0 2)"));
        Ok(if !s.contains(":named s0") {
            b"sat ((d0 4))".to_vec()
        } else if s.contains(":named s2") {
            b"unsat (s0 s2)".to_vec()
        } else {
            b"sat ((d0 2))".to_vec()
        })
    };
    assert_eq!(
        minimal_core(&q, raw, 4, until, probe).unwrap(),
        Core {
            sites: vec![0, 2],
            minimal: true,
            stopped: None
        }
    );
    assert!(!minimal_core(&q, raw, 1, until, probe).unwrap().minimal);
    assert!(minimal_core(&q, b"unsat (s1)", 4, until, probe).is_err());
    assert!(minimal_core(&q, raw, 0, until, probe).is_err());
    assert!(minimal_core(&q, raw, 4, Instant::now(), |_, _| panic!()).is_err());
    assert!(minimal_core(&q, raw, 4, until, |_, _| Ok(b"unknown".to_vec())).is_err());
}

fn frames(calls: &[Call; 2], bytes: &[u8]) -> Vec<u8> {
    use mf_types::{ObjectType, RequestId};
    use mf_wire::{
        Codec, Frame, Message,
        record::{Capture, Chunk, Final, NamedObject, Outcome},
    };
    let codec = Codec::new(mf_wire::MAX_BYTES, mf_wire::MAX_DEPTH, &[mf_wire::JOBS]).unwrap();
    let mut raw = Vec::new();
    let mut send = |body| {
        codec
            .send(
                &mut raw,
                Frame {
                    request: RequestId::from_raw(1),
                    body,
                },
            )
            .unwrap()
    };
    let attempt = calls[0].attempt;
    send(Message::Capture(Capture {
        attempt,
        sequence: Some(1),
        design: calls[0].artifact.clone(),
        case: Some(0),
        repeat: Some(0),
        seed: calls[1].seed,
        nonfinite: Some(0),
        ..Default::default()
    }));
    let mut seq = 2;
    for (i, part) in bytes.chunks(mf_wire::MAX_PART_BYTES).enumerate() {
        send(Message::Chunk(Chunk {
            attempt,
            sequence: Some(seq),
            name: Some("reply".into()),
            offset: Some((i * mf_wire::MAX_PART_BYTES) as u64),
            data: Some(part.to_vec()),
        }));
        seq += 1;
    }
    send(Message::Final(Final {
        attempt,
        sequence: Some(seq),
        outcome: Some(Outcome::Complete as i32),
        outputs: vec![NamedObject {
            name: Some("reply".into()),
            object: Some(ObjectType::BLOB.id_of(bytes).as_bytes().to_vec()),
            length: Some(bytes.len() as u64),
        }],
        reason: None,
    }));
    raw
}

fn output(calls: &[Call; 2], bytes: &[u8]) -> Output {
    let mut output = Output::default();
    output.append(&frames(calls, bytes));
    output
}

fn search<'q, 'a>(
    q: &'q Question<'a>,
    preset: Preset,
    budget: SearchLimits,
    mut run: impl FnMut(Engine, &Commands, Instant) -> Result<Vec<u8>, SearchIssue>,
) -> SearchReport<'q, 'a> {
    super::search(
        q,
        preset,
        budget,
        1..,
        |engine, commands, calls, deadline| {
            assert_eq!(
                calls[0].artifact(),
                mf_types::ObjectType::BLOB
                    .id_of(commands.input().as_bytes())
                    .as_bytes()
            );
            Ok(output(calls, &run(engine, commands, deadline)?))
        },
    )
}

fn minimal_core(
    q: &Question<'_>,
    raw: &[u8],
    count: usize,
    deadline: Instant,
    mut probe: impl FnMut(&Commands, Instant) -> Result<Vec<u8>, SearchIssue>,
) -> Result<Core, SearchIssue> {
    let mut report = search(q, Preset::Balanced, limits(), |_, _, _| Ok(raw.to_vec()));
    report.minimal_core(
        count,
        SearchLimits {
            deadline,
            ..limits()
        },
        2..,
        |_, cmd, calls, until| Ok(output(calls, &probe(cmd, until)?)),
    )
}

#[test]
fn another_attempt_cannot_replace_the_second_check_or_a_deletion() {
    let (scope, sites) = pins();
    let q = check_widths(&scope, &sites).unwrap();
    let mut previous = None;
    let report = super::search(&q, Preset::Strict, limits(), 1.., |engine, _, calls, _| {
        if engine == Engine::Z3 {
            previous = Some(output(calls, b"unsat (s0 s1)"));
            return Ok(output(calls, b"unsat (s0 s1)"));
        }
        Ok(previous.take().unwrap())
    });
    assert_eq!(
        report.outcome(),
        SearchOutcome::Inconclusive(&SearchIssue::WrongReply)
    );
    assert!(!report.independent_check());

    let mut report = search(&q, Preset::Balanced, limits(), |_, _, _| {
        Ok(b"unsat (s0 s1)".to_vec())
    });
    let mut old = None;
    let core = report.minimal_core(3, limits(), 2.., |_, _, calls, _| {
        if let Some(copy) = old.take() {
            return Ok(copy);
        }
        old = Some(output(calls, b"unsat (s0 s1)"));
        Ok(output(calls, b"unsat (s0 s1)"))
    });
    assert_eq!(core, Err(SearchIssue::WrongReply));
}

#[test]
fn a_fenced_or_changed_answer_is_never_read_as_a_decision() {
    let p = length(None);
    let q = check_lengths(&p).unwrap();
    for fenced in [true, false] {
        let report = super::search(&q, Preset::Balanced, limits(), 1.., |_, _, calls, _| {
            let mut answer = output(calls, b"unsat");
            if fenced {
                answer.fence();
            } else {
                let mut raw = frames(calls, b"unsat");
                let i = raw.windows(5).position(|w| w == b"unsat").unwrap();
                raw[i..i + 5].copy_from_slice(b"sat  ");
                answer = Output::default();
                answer.append(&raw);
            }
            Ok(answer)
        });
        assert_eq!(report.primary(), &Err(SearchIssue::WrongReply));
    }
    for attempts in [vec![], vec![0]] {
        let report = super::search(
            &q,
            Preset::Balanced,
            limits(),
            attempts.into_iter(),
            |_, _, _, _| panic!(),
        );
        assert_eq!(report.primary(), &Err(SearchIssue::WrongReply));
    }
}

#[test]
fn read_the_verified_reply_across_chunks_within_the_total_budget() {
    let p = length(None);
    let q = check_lengths(&p).unwrap();
    let mut bytes = vec![b' '; mf_wire::MAX_PART_BYTES - 2];
    bytes.extend_from_slice(b"unknown\n(:reason-unknown timeout)");
    let mut budget = limits();
    budget.reply_bytes = bytes.len();
    let report = search(&q, Preset::Balanced, budget, |_, _, _| Ok(bytes.clone()));
    assert_eq!(report.primary(), &Err(SearchIssue::Timeout));
    budget.reply_bytes -= 1;
    let short = search(&q, Preset::Balanced, budget, |_, _, _| Ok(bytes.clone()));
    assert_eq!(
        short.primary(),
        &Err(SearchIssue::Budget(Meter::OutputBytes))
    );
}

#[test]
fn foreign_proofs_wait_for_the_supervised_guest() {
    use mf_platform::supervisor::{Origin, Tier};
    use mf_wire::record::Control;
    let request = judge_placement();
    assert_eq!(request.tier, Tier::Vm);
    assert_eq!(request.origin, Origin::Foreign);
    for control in [
        Control::TreeStop,
        Control::HardMemory,
        Control::WallTime,
        Control::CpuTime,
        Control::ProcessCount,
        Control::Disk,
        Control::OutputSize,
        Control::NoNetwork,
        Control::FileScope,
        Control::HandleScope,
        Control::EmptyEnvironment,
    ] {
        assert!(request.needs.contains(&control), "{control:?}");
    }
    let refusal = place_judge().unwrap_err();
    assert_eq!(refusal.unavailable, Tier::Vm);
    assert!(refusal.eligible.is_empty());
    assert!(!refusal.reason.is_empty());
}
