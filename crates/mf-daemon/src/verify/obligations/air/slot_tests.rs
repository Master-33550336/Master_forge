use super::*;
use mf_air::Op;
use mf_types::Reason as Refusal;
use mf_types::records::{
    Action, Answer, CheckResult, ClaimSite, FiniteAnswer, FiniteRequest, FiniteResponse, Set,
    SitePosition, Slot,
};

// Budgets for this small fixture only.
const FIXTURE_BYTES: usize = 8192;
const FIXTURE_DEPTH: usize = 16;

fn segment() -> (RetainedSites, ObjectId) {
    let mut b = AirBuilder::new();
    let ty = Type::f32([Dim::Lit(2)]);
    let x = b.op(Op::builtin("input", ty.clone(), 0), &[]);
    let sum = b.op(Op::builtin("add", ty, 0), &[x, x]);
    let r = b.region(&[], &[sum]);
    let bytes = b.encode_segment(r).unwrap();
    let id = ObjectType::AIR_SEGMENT.id_of(&bytes);
    let limits = inspection::Limits {
        nodes: 3,
        depth: 3,
        bytes: bytes.len(),
        items: bytes.len(),
    };
    (
        retained_sites(&bytes, id, &inspection::lock(), limits).unwrap(),
        id,
    )
}

fn declarations(row: usize, link: LinkPosition, source: usize) -> Result<Vec<Slot>, Refusal> {
    let (site, use_position) = match (row, link, source) {
        (1, LinkPosition::Operand(i @ 0..=1), 0) => (
            ClaimSite::Site(Box::new(SitePosition {
                region: [1; 32],
                path: vec![],
                position: 1,
            })),
            i as u64,
        ),
        (2, LinkPosition::Exit(0), 1) => (ClaimSite::Boundary([2; 32]), 0),
        _ => return Err(Refusal::Malformed),
    };
    Ok((0..2)
        .map(|clause_ordinal| Slot {
            action: Action::Compile,
            site: site.clone(),
            use_position,
            port: 0,
            rule_version: 1,
            clause_ordinal,
            kind: "shape".into(),
            variant: None,
            claim: [clause_ordinal as u8; 32],
            applicability: "required".into(),
        })
        .collect())
}

fn required() -> FiniteRequest {
    segment()
        .0
        .required_uses(Action::Compile, declarations)
        .unwrap()
}

fn reconcile_fixture(
    required: &FiniteRequest,
    generated: &FiniteRequest,
    response: &FiniteResponse,
) -> Result<Reconciliation, Refusal> {
    reconcile(required, generated, response, FIXTURE_BYTES, FIXTURE_DEPTH)
}

fn responses(request: &FiniteRequest) -> FiniteResponse {
    let bytes = request.encode(FIXTURE_BYTES, FIXTURE_DEPTH).unwrap();
    let answers = request
        .required
        .iter()
        .map(|slot| FiniteAnswer {
            slot: slot.clone(),
            answer: Answer {
                claim: slot.claim,
                uses: vec![],
                challenge: None,
                solution: None,
                producer: [3; 32],
                tool_closure: [4; 32],
                result: CheckResult::Unverified,
                scope: [5; 32],
                evidence: None,
                dependencies: vec![],
                residual_trust: Set(vec![]),
                attempt: 0,
                cost: [6; 32],
            },
        })
        .collect();
    FiniteResponse {
        request: *ObjectType::BLOB.id_of(&bytes).as_bytes(),
        answers,
    }
}

#[test]
fn ordered_links_expand_in_source_then_declaration_order() {
    let (sites, id) = segment();
    let request = sites.required_uses(Action::Compile, declarations).unwrap();
    assert_eq!(request.design, *id.as_bytes());
    assert_eq!(
        request
            .required
            .iter()
            .map(|s| (s.use_position, s.clause_ordinal))
            .collect::<Vec<_>>(),
        [(0, 0), (0, 1), (1, 0), (1, 1), (0, 0), (0, 1)]
    );
    assert!(matches!(request.required[4].site, ClaimSite::Boundary(_)));
    let bytes = request.encode(FIXTURE_BYTES, FIXTURE_DEPTH).unwrap();
    let generated = FiniteRequest::decode(&bytes, FIXTURE_BYTES, FIXTURE_DEPTH).unwrap();
    let bytes = responses(&generated)
        .encode(FIXTURE_BYTES, FIXTURE_DEPTH)
        .unwrap();
    let response = FiniteResponse::decode(&bytes, FIXTURE_BYTES, FIXTURE_DEPTH).unwrap();
    let report = reconcile_fixture(&request, &generated, &response).unwrap();
    assert_eq!(report.generated, [SlotStatus::Match; 6]);
    assert_eq!(report.answers, [SlotStatus::Match; 6]);
    assert_eq!(response.answers[0].answer.result, CheckResult::Unverified);
}

#[test]
fn no_silent_skip_or_rebinding_of_retained_use() {
    let (sites, _) = segment();
    assert_eq!(
        sites.required_uses(Action::Train, declarations),
        Err(Refusal::Malformed)
    );
    assert_eq!(
        sites.required_uses(Action::Compile, |r, p, s| {
            if p == LinkPosition::Operand(1) {
                Ok(vec![])
            } else {
                declarations(r, p, s)
            }
        }),
        Err(Refusal::Missing)
    );
    assert_eq!(
        sites.required_uses(Action::Compile, |r, p, s| {
            let mut slots = declarations(r, p, s)?;
            slots[1].use_position = 0;
            Ok(slots)
        }),
        Err(Refusal::Malformed)
    );
}

#[test]
fn blank_applicability_is_a_missing_required_reason() {
    let (sites, _) = segment();
    for blank in ["", " \t\n", "\u{2003}"] {
        let request = sites.required_uses(Action::Compile, |row, link, source| {
            let mut slots = declarations(row, link, source)?;
            if link == LinkPosition::Operand(1) {
                slots[1].applicability = blank.into();
            }
            Ok(slots)
        });
        assert_eq!(request, Err(Refusal::Missing), "reason {blank:?}");
    }
}

#[test]
fn missing_duplicate_surplus_and_reordered_uses_on_both_sides() {
    use SlotStatus::{Duplicate, Match, Missing, Surplus, WrongField};
    let expected = required();
    for (index, status) in [(5, Missing), (2, Duplicate), (6, Surplus), (0, WrongField)] {
        let mut generated = expected.clone();
        let slots = &mut generated.required;
        match status {
            Missing => {
                slots.pop();
            }
            Duplicate => slots[2] = slots[0].clone(),
            Surplus => {
                let mut extra = slots[0].clone();
                extra.port = 1;
                slots.push(extra);
            }
            WrongField => slots.swap(0, 1),
            Match => unreachable!(),
        }
        let mut response = responses(&generated);
        let report = reconcile_fixture(&expected, &generated, &response).unwrap();
        assert_eq!(report.generated[index], status);
        assert_eq!(report.answers[index], status);
        response.request = responses(&expected).request;
        let report = reconcile_fixture(&expected, &expected, &response).unwrap();
        assert_eq!(report.generated, [Match; 6]);
        assert_eq!(report.answers[index], status);
    }
}

#[test]
fn every_slot_field_and_answer_claim_are_bound() {
    let expected = required();
    for field in 0..10 {
        let mut generated = expected.clone();
        let slot = &mut generated.required[0];
        match field {
            0 => slot.action = Action::Train,
            1 => slot.site = ClaimSite::Boundary([9; 32]),
            2 => slot.use_position = 3,
            3 => slot.port = 1,
            4 => slot.rule_version += 1,
            5 => slot.clause_ordinal = 3,
            6 => slot.kind.push('x'),
            7 => slot.variant = Some([9; 32]),
            8 => slot.claim[0] = 9,
            _ => slot.applicability.clear(),
        }
        let report = reconcile_fixture(&expected, &generated, &responses(&generated)).unwrap();
        assert_eq!(report.generated[0], SlotStatus::WrongField);
        assert_eq!(report.answers[0], SlotStatus::WrongField);
    }
    let mut response = responses(&expected);
    response.answers[0].answer.claim[0] ^= 1;
    assert_eq!(
        reconcile_fixture(&expected, &expected, &response)
            .unwrap()
            .answers[0],
        SlotStatus::WrongField
    );
}

#[test]
fn request_and_design_must_match() {
    let expected = required();
    let mut generated = expected.clone();
    generated.design[0] ^= 1;
    assert_eq!(
        reconcile_fixture(&expected, &generated, &responses(&generated)).unwrap_err(),
        Refusal::Digest
    );
    let mut response = responses(&expected);
    response.request[0] ^= 1;
    assert_eq!(
        reconcile_fixture(&expected, &expected, &response).unwrap_err(),
        Refusal::Digest
    );
}

#[test]
fn caller_limits_bound_the_request_and_slot_keys() {
    let request = required();
    let response = responses(&request);
    let size = request.encode(FIXTURE_BYTES, FIXTURE_DEPTH).unwrap().len();
    let report = reconcile(&request, &request, &response, size, FIXTURE_DEPTH).unwrap();
    assert_eq!(report.generated, [SlotStatus::Match; 6]);
    assert_eq!(report.answers, [SlotStatus::Match; 6]);
    assert_eq!(
        reconcile(&request, &request, &response, size - 1, FIXTURE_DEPTH).unwrap_err(),
        Refusal::Size
    );
    assert_eq!(
        reconcile(&request, &request, &response, size, 1).unwrap_err(),
        Refusal::Depth
    );

    // The generated request fits, but a missing slot needs a larger key.
    let empty = FiniteRequest {
        design: request.design,
        required: vec![],
    };
    let empty_response = responses(&empty);
    let empty_size = empty.encode(size, FIXTURE_DEPTH).unwrap().len();
    assert_eq!(
        reconcile(&request, &empty, &empty_response, empty_size, FIXTURE_DEPTH).unwrap_err(),
        Refusal::Size
    );
    // A depth of two is enough for the empty request and its list.
    empty.encode(size, 2).unwrap();
    assert_eq!(
        reconcile(&request, &empty, &empty_response, size, 2).unwrap_err(),
        Refusal::Depth
    );

    // The same budget must reach surplus answer slots too.
    let mut extra = response;
    extra.request = empty_response.request;
    assert_eq!(
        reconcile(&empty, &empty, &extra, empty_size, FIXTURE_DEPTH).unwrap_err(),
        Refusal::Size
    );
    assert_eq!(
        reconcile(&empty, &empty, &extra, size, 2).unwrap_err(),
        Refusal::Depth
    );
}
