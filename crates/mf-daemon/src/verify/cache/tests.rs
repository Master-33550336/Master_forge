use super::*;
use mf_types::records::{
    Binder, ClaimSite, NonEmpty, Polarity, Quantifier, Semantics, Set, Witness,
};
use mf_types::records::{Claim, Subject};

const LIMITS: Limits = Limits {
    bytes: 65536,
    depth: 32,
};

fn id(bytes: &[u8]) -> Id {
    *ObjectType::BLOB.id_of(bytes).as_bytes()
}

fn inputs() -> Inputs {
    let (declaration, reads) = super::reads_tests::observations();
    let subject = Subject {
        source_closure: NonEmpty(vec![[1; 32]]),
        profile: mf_air::se3::PROFILE.into(),
        schema: *mf_air::se3::schema(),
        entry: [2; 32],
        projections: vec![[3; 32]],
        site: ClaimSite::Boundary([4; 32]),
        level: Semantics::RealSpec,
        carrier: [5; 32],
        primitives: vec![],
        interpretations: vec![],
        boundary: [6; 32],
        domain: [7; 32],
        start: [8; 32],
        transition: [9; 32],
        reset: [10; 32],
        observation: [11; 32],
        order: [12; 32],
        learning: None,
        plan: None,
        executable: None,
        target: None,
        workload: None,
    };
    let claim = Claim {
        subject: id(&subject.encode(LIMITS.bytes, LIMITS.depth).unwrap()),
        property: [13; 32],
        template_version: 1,
        binders: vec![Binder {
            position: 0,
            type_id: [14; 32],
        }],
        quantifier: Quantifier::Universal,
        polarity: Polarity::Positive,
        domain: subject.domain,
        guards: vec![[15; 32]],
        hypotheses: vec![[16; 32]],
        body: [17; 32],
        outcome: [18; 32],
        permitted_assumptions: Set(vec![]),
    };
    Inputs {
        subject,
        claim,
        uses: vec![],
        declaration,
        reads,
        class: Class::Structural,
        statement_key: [19; 32],
        scope: [20; 32],
        policy: [21; 32],
        dependencies: vec![[22; 32], [23; 32]],
        producer: [24; 32],
        proof: None,
    }
}

fn answer(i: &Inputs, result: CheckResult) -> Answer {
    Answer {
        claim: id(&i.claim.encode(LIMITS.bytes, LIMITS.depth).unwrap()),
        uses: vec![],
        challenge: None,
        solution: None,
        producer: i.producer,
        tool_closure: i.declaration.executable_closure,
        result,
        scope: i.scope,
        evidence: Some(Witness::Witness([25; 32])),
        dependencies: i.dependencies.clone(),
        residual_trust: Set(vec![]),
        attempt: 1,
        cost: [26; 32],
    }
}

fn entry(i: &Inputs) -> (Cache, Answer, ObjectId) {
    let a = answer(i, CheckResult::Proven);
    let expected = ObjectType::BLOB.id_of(&a.encode(LIMITS.bytes, LIMITS.depth).unwrap());
    let mut cache = Cache::default();
    let binding = i.binding(LIMITS).unwrap();
    for _ in 0..2 {
        cache.insert(&binding, expected, &a, None, LIMITS).unwrap();
    }
    (cache, a, expected)
}

#[test]
fn changing_a_binding_misses_by_name_before_reopening_or_judging() {
    let i = inputs();
    let (cache, _, _) = entry(&i);
    type Change = (&'static str, fn(&mut Inputs));
    let changes: [Change; 8] = [
        ("policy", |i| i.policy[0] ^= 1),
        ("scope", |i| i.scope[0] ^= 1),
        ("producer", |i| i.producer[0] ^= 1),
        ("dependencies", |i| i.dependencies.swap(0, 1)),
        ("reads", |i| i.reads.catalog_generation += 1),
        ("claim", |i| i.claim.polarity = Polarity::Negative),
        ("claim", |i| i.claim.hypotheses.clear()),
        ("claim", |i| i.claim.binders[0].type_id[0] ^= 1),
    ];
    for (field, change) in changes {
        let mut changed = i.clone();
        change(&mut changed);
        let b = changed.binding(LIMITS).unwrap();
        let outcome = cache.lookup(
            &b,
            LIMITS,
            |_| panic!("stale lookup"),
            |_| panic!("stale gate"),
        );
        assert_eq!(outcome, Lookup::Miss(vec![field]));
    }
}

fn encoded(a: &Answer) -> Vec<u8> {
    a.encode(LIMITS.bytes, LIMITS.depth).unwrap()
}

#[test]
fn a_hit_rechecks_the_current_gate_and_never_reuses_permission() {
    let i = inputs();
    let (cache, a, expected) = entry(&i);
    let b = i.binding(LIMITS).unwrap();
    let data = encoded(&a);
    for allow in [true, false, true] {
        let result = cache.lookup(
            &b,
            LIMITS,
            |key| {
                assert_eq!(key, expected);
                Some(&data)
            },
            |choices| {
                assert_eq!(choices.len(), 1);
                assert_eq!(choices[0].answer, a);
                if allow {
                    Ok(expected)
                } else {
                    Err("Current gate needs more checks.")
                }
            },
        );
        if allow {
            assert_eq!(
                result,
                Lookup::Hit {
                    answer: expected,
                    proof_identity: None
                }
            );
        } else {
            assert_eq!(
                result,
                Lookup::HitButGateReject("Current gate needs more checks.")
            );
        }
    }
    assert!(matches!(
        cache.lookup(
            &b,
            LIMITS,
            |_| Some(&data),
            |_| Ok(ObjectId::from_bytes([35; 32]))
        ),
        Lookup::HitButGateReject(_)
    ));
}

#[test]
fn missing_swapped_and_damaged_payloads_miss_before_the_gate() {
    let i = inputs();
    let (mut cache, a, expected) = entry(&i);
    let b = i.binding(LIMITS).unwrap();
    let mut swapped = a.clone();
    swapped.scope[0] ^= 1;
    let data = encoded(&swapped);
    let replacement = ObjectType::BLOB.id_of(&data);
    for key in [expected, replacement] {
        assert!(cache.insert(&b, key, &swapped, None, LIMITS).is_err());
    }
    let mut damaged = encoded(&a);
    damaged.pop();
    for bytes in [None, Some(data.as_slice()), Some(&damaged)] {
        assert!(matches!(
            cache.lookup(&b, LIMITS, |_| bytes, |_| panic!("wrong payload")),
            Lookup::Miss(_)
        ));
    }
}

#[test]
fn contradictory_results_stay_in_the_index_and_block_reuse() {
    let i = inputs();
    let (mut cache, a, key) = entry(&i);
    let b = i.binding(LIMITS).unwrap();
    let mut negative = answer(&i, CheckResult::Disproven);
    negative.evidence = Some(Witness::Counterexample([29; 32]));
    negative.attempt += 1;
    let positive = encoded(&a);
    let other = encoded(&negative);
    let second = ObjectType::BLOB.id_of(&other);
    cache.insert(&b, second, &negative, None, LIMITS).unwrap();
    let mut opened = Vec::new();
    let result = cache.lookup(
        &b,
        LIMITS,
        |k| {
            opened.push(k);
            Some(if k == key { &positive } else { &other })
        },
        |_| panic!("unresolved conflict"),
    );
    assert_eq!(opened.len(), 2);
    assert!(matches!(result, Lookup::HitButGateReject(_)));
}

#[test]
fn an_open_attempt_remains_visible_without_answering_a_new_request() {
    let i = inputs();
    let b = i.binding(LIMITS).unwrap();
    for result in [
        CheckResult::Unverified,
        CheckResult::Inconclusive("Budget".into()),
    ] {
        let a = answer(&i, result);
        let bytes = encoded(&a);
        let key = ObjectType::BLOB.id_of(&bytes);
        let mut cache = Cache::default();
        cache.insert(&b, key, &a, None, LIMITS).unwrap();
        assert!(matches!(
            cache.lookup(
                &b,
                LIMITS,
                |_| Some(&bytes),
                |records| {
                    assert_eq!(records[0].answer.result, a.result);
                    Ok(key)
                }
            ),
            Lookup::HitButGateReject(_)
        ));
    }
}

#[test]
fn an_unresolved_or_wrong_subject_cannot_be_bound() {
    let i = inputs();
    let mut other = i.clone();
    other.subject.start[0] ^= 1;
    assert!(other.binding(LIMITS).is_err());
    other.claim.subject = id(&other.subject.encode(LIMITS.bytes, LIMITS.depth).unwrap());
    assert_ne!(
        other.binding(LIMITS).unwrap().id(),
        i.binding(LIMITS).unwrap().id()
    );
    other.subject.profile = "candidate".into();
    other.claim.subject = id(&other.subject.encode(LIMITS.bytes, LIMITS.depth).unwrap());
    assert!(other.binding(LIMITS).is_err());
    assert!(
        i.binding(Limits {
            bytes: 31,
            ..LIMITS
        })
        .is_err()
    );
    assert!(i.binding(Limits { depth: 1, ..LIMITS }).is_err());
}

#[test]
fn the_proof_target_and_the_result_cannot_be_exchanged() {
    let mut i = inputs();
    let (mut cache, a, key) = entry(&i);
    i.proof = Some(ProofTarget {
        theorem: "ArchCalc.infer_sound".into(),
        challenge: [33; 32],
        definition_closure: [34; 32],
        toolchain: [35; 32],
    });
    let b = i.binding(LIMITS).unwrap();
    assert!(cache.insert(&b, key, &a, None, LIMITS).is_err());
    let Lookup::Miss(fields) = cache.lookup(
        &b,
        LIMITS,
        |_| panic!("wrong target"),
        |_| panic!("wrong gate"),
    ) else {
        panic!("expected a miss")
    };
    assert_eq!(
        fields,
        ["challenge", "definition_closure", "theorem", "toolchain"]
    );
}

#[test]
fn one_answer_cannot_be_inserted_under_another_statement() {
    let mut i = inputs();
    let (mut cache, a, key) = entry(&i);
    i.statement_key[0] ^= 1;
    assert!(
        cache
            .insert(&i.binding(LIMITS).unwrap(), key, &a, None, LIMITS)
            .is_err()
    );
}

fn proof_record() -> (Inputs, Answer, ProofReceipt) {
    use mf_types::records::{CheckerRecord, ProofEvidence, ProofScope};
    let mut i = inputs();
    let target = ProofTarget {
        theorem: "ArchCalc.infer_sound".into(),
        challenge: [33; 32],
        definition_closure: [34; 32],
        toolchain: [35; 32],
    };
    i.proof = Some(target.clone());
    let binding = i.binding(LIMITS).unwrap();
    let mut a = answer(&i, CheckResult::Unverified);
    a.challenge = Some(target.challenge);
    a.solution = Some([36; 32]);
    let mut p = ProofReceipt {
        obligation_hash: *binding.obligation_hash().as_bytes(),
        binding: *binding.id().as_bytes(),
        evidence: ProofEvidence {
            kind: "lean-kernel".into(),
            checkers: vec![CheckerRecord {
                id: [37; 32],
                ok: true,
                claim: a.claim,
                run: [38; 32],
            }],
            axioms: Set(vec![]),
            proof_identity: [39; 32],
            result: a.result.clone(),
        },
        provenance: [0; 32],
        theorem: target.theorem,
        statement_key: i.statement_key,
        kernels_accepted: Set(vec![]),
        toolchain: target.toolchain,
        claim: a.claim,
        challenge: target.challenge,
        solution: a.solution.unwrap(),
        definition_closure: target.definition_closure,
        checked_artifacts: vec![[40; 32]],
        terms: [41; 32],
        logs: [42; 32],
        axiom_audit: [43; 32],
        scope: ProofScope,
    };
    p.provenance = *Binding::provenance(&a, &p).as_bytes();
    (i, a, p)
}

#[test]
fn changes_to_the_proof_or_checker_cannot_keep_the_old_provenance() {
    let (i, a, p) = proof_record();
    let binding = i.binding(LIMITS).unwrap();
    let changes: [fn(&mut ProofReceipt); 12] = [
        |p| p.claim[0] ^= 1,
        |p| p.evidence.checkers[0].claim[0] ^= 1,
        |p| p.evidence.checkers[0].ok = false,
        |p| p.evidence.checkers[0].run[0] ^= 1,
        |p| p.evidence.proof_identity[0] ^= 1,
        |p| p.checked_artifacts.clear(),
        |p| p.terms[0] ^= 1,
        |p| p.logs[0] ^= 1,
        |p| p.axiom_audit[0] ^= 1,
        |p| p.evidence.axioms.0.push("propext".into()),
        |p| p.evidence.kind.push('x'),
        |p| p.provenance[0] ^= 1,
    ];
    for (n, change) in changes.into_iter().enumerate() {
        let mut changed = p.clone();
        change(&mut changed);
        assert!(
            binding.check(&a, Some(&changed)).is_err(),
            "change {n} kept the old provenance"
        );
    }
}

#[test]
fn a_stale_proof_misses_before_any_judge_call_and_an_exact_one_still_waits() {
    let (mut i, a, p) = proof_record();
    let b = i.binding(LIMITS).unwrap();
    let data = encoded(&a);
    let key = ObjectType::BLOB.id_of(&data);
    let bytes = p.encode(LIMITS.bytes, LIMITS.depth).unwrap();
    let proof = ObjectType::BLOB.id_of(&bytes);
    let mut cache = Cache::default();
    assert!(cache.insert(&b, key, &a, Some((key, &p)), LIMITS).is_err());
    cache
        .insert(&b, key, &a, Some((proof, &p)), LIMITS)
        .unwrap();
    let judge = |_: &[Candidate]| panic!("No judge placement");
    let open = |id| {
        if id == key {
            Some(data.as_slice())
        } else {
            Some(bytes.as_slice())
        }
    };
    assert_eq!(
        cache.lookup(&b, LIMITS, |_| Some(&data), judge),
        Lookup::Miss(vec!["proof"])
    );
    assert!(matches!(
        cache.lookup(&b, LIMITS, open, judge),
        Lookup::HitButGateReject(_)
    ));
    i.proof.as_mut().unwrap().toolchain[0] ^= 1;
    let changed = i.binding(LIMITS).unwrap();
    assert_eq!(
        cache.lookup(&changed, LIMITS, |_| panic!("stale read"), judge),
        Lookup::Miss(vec!["toolchain"])
    );
}

#[test]
fn the_numerical_consumer_gets_both_results_in_order_without_a_single_cached_vote() {
    let mut i = inputs();
    i.class = Class::Numerical;
    let (mut cache, a, key) = entry(&i);
    let b = i.binding(LIMITS).unwrap();
    let mut negative = answer(&i, CheckResult::Disproven);
    negative.evidence = Some(Witness::Counterexample([29; 32]));
    let positive = encoded(&a);
    let other = encoded(&negative);
    let second = ObjectType::BLOB.id_of(&other);
    cache.insert(&b, second, &negative, None, LIMITS).unwrap();
    let mut received = Vec::new();
    let result = cache.lookup(
        &b,
        LIMITS,
        |k| Some(if k == key { &positive } else { &other }),
        |choices| {
            received.extend(choices.iter().map(|c| c.id));
            Ok(key)
        },
    );
    assert_eq!(received, [key, second]);
    assert!(matches!(result, Lookup::HitButGateReject(_)));
}

#[test]
fn updating_both_result_labels_cannot_reuse_the_original_proof_run() {
    let (i, mut a, mut p) = proof_record();
    a.result = CheckResult::Inconclusive("Budget".into());
    p.evidence.result = a.result.clone();
    assert!(i.binding(LIMITS).unwrap().check(&a, Some(&p)).is_err());
}

#[test]
fn disagreement_on_the_same_claim_survives_a_change_of_producer() {
    let i = inputs();
    let (mut cache, a, key) = entry(&i);
    let b = i.binding(LIMITS).unwrap();
    let mut second = i.clone();
    second.producer[0] ^= 1;
    let mut negative = answer(&second, CheckResult::Disproven);
    negative.evidence = Some(Witness::Counterexample([41; 32]));
    let bytes = encoded(&negative);
    let original = encoded(&a);
    let other = ObjectType::BLOB.id_of(&bytes);
    cache
        .insert(
            &second.binding(LIMITS).unwrap(),
            other,
            &negative,
            None,
            LIMITS,
        )
        .unwrap();
    let result = cache.lookup(
        &b,
        LIMITS,
        |id| Some(if id == key { &original } else { &bytes }),
        |_| Ok(key),
    );
    assert!(matches!(result, Lookup::HitButGateReject(_)));
}

#[test]
fn ordered_premises_and_the_instantiation_edge_bind_each_use() {
    use mf_types::records::{Substitution, Use};
    let mut i = inputs();
    let mut a = answer(&i, CheckResult::Proven);
    i.uses.push(Use {
        parent: a.claim,
        slot: [51; 32],
        child: [52; 32],
        substitution: vec![Substitution {
            binder: 0,
            term: [53; 32],
        }],
        guards: vec![],
        premises: vec![[54; 32], [55; 32]],
        frame_proofs: vec![[56; 32]],
        interaction_proofs: vec![],
        projected_conclusions: vec![[57; 32]],
        remaining_assumptions: Set(vec![]),
    });
    let b = i.binding(LIMITS).unwrap();
    let mut cache = Cache::default();
    assert!(
        cache
            .insert(&b, ObjectType::BLOB.id_of(&encoded(&a)), &a, None, LIMITS)
            .is_err()
    );
    a.uses
        .push(id(&i.uses[0].encode(LIMITS.bytes, LIMITS.depth).unwrap()));
    cache
        .insert(&b, ObjectType::BLOB.id_of(&encoded(&a)), &a, None, LIMITS)
        .unwrap();
    for n in 0..4 {
        let mut changed = i.clone();
        let edge = &mut changed.uses[0];
        match n {
            0 => edge.premises.swap(0, 1),
            1 => edge.frame_proofs.clear(),
            2 => edge.substitution[0].term[0] ^= 1,
            _ => edge.projected_conclusions[0][0] ^= 1,
        }
        let current = changed.binding(LIMITS).unwrap();
        assert_eq!(
            cache.lookup(
                &current,
                LIMITS,
                |_| panic!("old instance"),
                |_| panic!("old instance")
            ),
            Lookup::Miss(vec!["uses"])
        );
    }
    i.uses[0].parent[0] ^= 1;
    assert!(i.binding(LIMITS).is_err());
}

#[test]
fn another_producers_answer_can_block_but_cannot_supply_the_hit() {
    let i = inputs();
    let (mut cache, a, key) = entry(&i);
    let b = i.binding(LIMITS).unwrap();
    let mut changed = i.clone();
    changed.producer[0] ^= 1;
    let peer = answer(&changed, CheckResult::Proven);
    let other = encoded(&peer);
    let bytes = encoded(&a);
    let second = ObjectType::BLOB.id_of(&other);
    cache
        .insert(
            &changed.binding(LIMITS).unwrap(),
            second,
            &peer,
            None,
            LIMITS,
        )
        .unwrap();
    let result = cache.lookup(
        &b,
        LIMITS,
        |id| Some(if id == key { &bytes } else { &other }),
        |choices| {
            assert_eq!(choices.len(), 1);
            assert_eq!(choices[0].id, key);
            Ok(second)
        },
    );
    assert!(matches!(result, Lookup::HitButGateReject(_)));
}

#[test]
fn the_budget_covers_the_whole_lookup_and_a_new_index_always_misses() {
    let i = inputs();
    let b = i.binding(LIMITS).unwrap();
    let (cache, a, _) = entry(&i);
    let data = encoded(&a);
    assert_eq!(
        Cache::default().lookup(&b, LIMITS, |_| panic!("no data"), |_| panic!("no data")),
        Lookup::Miss(vec!["obligation"])
    );
    for limits in [
        Limits {
            bytes: data.len() - 1,
            ..LIMITS
        },
        Limits { depth: 1, ..LIMITS },
    ] {
        assert_eq!(
            cache.lookup(&b, limits, |_| Some(&data), |_| panic!("over budget")),
            Lookup::Miss(vec!["answer"])
        );
    }
}

#[test]
fn a_receipt_cannot_change_the_ideal_model_limit() {
    let (_, _, proof) = proof_record();
    let mut bytes = proof.encode(LIMITS.bytes, LIMITS.depth).unwrap();
    let scope = mf_types::records::ProofScope::BYTES;
    assert!(bytes.ends_with(scope));
    assert_eq!(
        ProofReceipt::decode(&bytes, LIMITS.bytes, LIMITS.depth).unwrap(),
        proof
    );
    let pos = bytes.len() - scope.len();
    bytes[pos] ^= 1;
    assert!(ProofReceipt::decode(&bytes, LIMITS.bytes, LIMITS.depth).is_err());
}
