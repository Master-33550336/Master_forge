use super::*;
use mf_types::records::{
    Action, Answer, CheckResult, ClaimSite, FiniteAnswer, FiniteRequest, FiniteResponse, Set,
    SitePosition, Slot,
};

pub(super) fn example() -> (FiniteRequest, FiniteResponse) {
    let mut request = FiniteRequest {
        design: [1; 32],
        required: vec![],
    };
    let mut answers = vec![];
    for port in [0, 1] {
        let slot = Slot {
            action: Action::Compile,
            site: ClaimSite::Site(Box::new(SitePosition {
                region: [2; 32],
                path: vec![1, 2],
                position: 3,
            })),
            use_position: port,
            port,
            rule_version: 1,
            clause_ordinal: 0,
            kind: "kind-é".into(),
            variant: None,
            claim: [3; 32],
            applicability: "applicability-é".into(),
        };
        request.required.push(slot.clone());
        answers.push(FiniteAnswer {
            slot,
            answer: Answer {
                claim: [3; 32],
                uses: vec![],
                challenge: None,
                solution: None,
                producer: [4; 32],
                tool_closure: [5; 32],
                result: CheckResult::Unverified,
                scope: [6; 32],
                evidence: None,
                dependencies: vec![],
                residual_trust: Set(vec![]),
                attempt: 1,
                cost: [7; 32],
            },
        });
    }
    let id = *ObjectType::BLOB
        .id_of(&request.encode(16384, 32).unwrap())
        .as_bytes();
    (
        request,
        FiniteResponse {
            request: id,
            answers,
        },
    )
}

#[test]
fn compare_every_use_before_any_credit_even_when_two_ports_share_a_claim() {
    let (required, response) = example();
    assert!(check_coverage(&required, &required, &response, 16384, 32).is_ok());
    for n in 0..11 {
        let mut generated = required.clone();
        let mut changed = response.clone();
        match n {
            0 => {
                changed.answers.pop();
            }
            1 => changed.request[0] ^= 1,
            2 => changed.answers[1] = changed.answers[0].clone(),
            3 => changed.answers.swap(0, 1),
            4 => changed.answers[1].answer.claim[0] ^= 1,
            5 => changed.answers[1].slot.applicability.push('x'),
            6 => changed.answers[1].slot.variant = Some([8; 32]),
            7 => generated.required[1] = generated.required[0].clone(),
            8 => generated.design[0] ^= 1,
            9 => changed.answers.push(changed.answers[1].clone()),
            _ => {
                generated.required.pop();
                changed.answers.pop();
            }
        }
        assert!(
            check_coverage(&required, &generated, &changed, 16384, 32).is_err(),
            "difference {n} went unnoticed"
        );
    }
}

#[test]
fn equal_counts_do_not_make_an_answer_for_another_child_applicable() {
    let (required, mut response) = example();
    let mut other = required.clone();
    other.design[0] ^= 1;
    response.request = *ObjectType::BLOB
        .id_of(&other.encode(16384, 32).unwrap())
        .as_bytes();
    assert!(check_coverage(&required, &required, &response, 16384, 32).is_err());
    assert!(check_coverage(&required, &other, &response, 16384, 32).is_err());
}

#[test]
fn empty_lists_and_over_budget_comparisons_never_count() {
    let (mut request, response) = example();
    assert!(check_coverage(&request, &request, &response, 1, 32).is_err());
    assert!(check_coverage(&request, &request, &response, 16384, 1).is_err());
    let size = request.encode(16384, 32).unwrap().len();
    assert!(check_coverage(&request, &request, &response, size, 32).is_err());
    request.required.clear();
    let empty = FiniteResponse {
        request: *ObjectType::BLOB
            .id_of(&request.encode(16384, 32).unwrap())
            .as_bytes(),
        answers: vec![],
    };
    assert!(check_coverage(&request, &request, &empty, 16384, 32).is_err());
}

#[test]
fn a_finite_answer_cannot_submit_a_proof() {
    let (required, mut response) = example();
    response.answers[1].answer.challenge = Some([9; 32]);
    assert!(check_coverage(&required, &required, &response, 16384, 32).is_err());
    response.answers[1].answer.challenge = None;
    response.answers[1].answer.solution = Some([9; 32]);
    assert!(check_coverage(&required, &required, &response, 16384, 32).is_err());
}

#[test]
fn attempt_every_required_check_after_an_inconclusive_result() {
    let (required, mut response) = example();
    response.answers[0].answer.result =
        CheckResult::Inconclusive("SufficientConditionFailed".into());
    let run = |work| {
        let budget = Budget {
            work,
            bytes: 16384,
            depth: 32,
            rows: 1,
            regions: 1,
        };
        check_all(&required, &required, budget, |i, _| {
            Ok(response.answers[i].answer.clone())
        })
    };
    assert!(run(1).is_err());
    assert_eq!(run(2).unwrap(), response);
}
