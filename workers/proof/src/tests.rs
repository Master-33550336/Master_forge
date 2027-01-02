use super::*;
use mf_types::records::ProofLayer::{Axioms, Build, Replay};
use std::time::Duration;

fn deadline() -> Instant {
    Instant::now() + Duration::from_secs(60)
}

#[test]
fn a_failed_step_stops_before_the_next_command() {
    for (index, stop) in [Build, Axioms, Replay].into_iter().enumerate() {
        let mut calls = 0;
        let error = check_library(deadline(), |_, _| {
            calls += 1;
            Ok(Some(i32::from(calls == index + 1)))
        })
        .unwrap_err();
        assert_eq!(calls, index + 1);
        if stop == Build {
            assert_eq!(error, LibraryError::ProofSearchFailed);
        } else {
            let LibraryError::Rejected(rejection) = error else {
                panic!("Expected a refusal for {stop:?}")
            };
            assert_eq!(rejection.layer, stop);
            assert!(!rejection.reason.is_empty());
        }
    }
}

#[test]
fn replay_needs_both_earlier_steps_and_returns_no_receipt() {
    let mut calls = Vec::new();
    let end = deadline();
    let result: Result<(), _> = check_library(end, |args, limit| {
        assert_eq!(limit, end);
        calls.push(args.join(" "));
        Ok(Some(0))
    });
    assert_eq!(result, Ok(()));
    assert_eq!(
        calls,
        [
            "build ArchCalc",
            "env lean ProofAudit.lean",
            "env leanchecker ArchCalc"
        ]
    );
}

#[test]
fn a_stopped_job_or_elapsed_budget_leaves_the_question_open() {
    assert_eq!(
        check_library(Instant::now(), |_, _| panic!("No budget to start")),
        Err(LibraryError::Budget(Build))
    );
    for (index, layer) in [Build, Axioms, Replay].into_iter().enumerate() {
        for (failure, expected) in [
            (Ok(None), LibraryError::Unavailable(layer.clone())),
            (
                Err(io::ErrorKind::NotFound),
                LibraryError::Unavailable(layer.clone()),
            ),
            (
                Err(io::ErrorKind::TimedOut),
                LibraryError::Budget(layer.clone()),
            ),
        ] {
            let mut calls = 0;
            let result = check_library(deadline(), |_, _| {
                calls += 1;
                if calls == index + 1 {
                    failure.map_err(io::Error::from)
                } else {
                    Ok(Some(0))
                }
            });
            assert_eq!(calls, index + 1);
            assert_eq!(result, Err(expected));
        }
    }
}
