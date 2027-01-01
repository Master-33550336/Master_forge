#![forbid(unsafe_code)]
//! One judge revision for a whole group, chosen before the run.

use mf_check::*;

fn frame(tag: u8, bytes: &[u8]) -> Vec<u8> {
    [&[tag][..], &(bytes.len() as u64).to_be_bytes(), bytes].concat()
}

fn field(name: &str, value: Vec<u8>) -> Vec<u8> {
    [frame(b's', name.as_bytes()), value].concat()
}

fn dims(shape: &[usize]) -> Vec<u8> {
    let all: Vec<u8> = shape
        .iter()
        .flat_map(|&d| {
            let raw = (d as u64).to_be_bytes();
            let first = raw.iter().position(|&b| b != 0).unwrap_or(7);
            let pad = usize::from(raw[first] >= 128);
            frame(b'i', &[&[0][..pad], &raw[first..]].concat())
        })
        .collect();
    frame(b'l', &all)
}

fn wire_tensor(dtype: &str, shape: &[usize], data: &[u8]) -> Vec<u8> {
    let body = [
        frame(b's', dtype.as_bytes()),
        dims(shape),
        frame(b'y', data),
    ];
    frame(b't', &body.concat())
}

fn run(evaluator: &str) -> Run {
    Run {
        subject: "model".into(),
        workload: "probe".into(),
        attempt: 1,
        epoch: 2,
        seeds: vec![7],
        input: "case".into(),
        reference: "cpu".into(),
        carry: "start".into(),
        provenance: "trace".into(),
        evaluator: evaluator.into(),
    }
}

fn work() -> Workload {
    Workload {
        id: "probe".into(),
        op: "linear".into(),
        t: 1024,
        d: 1,
        c: 1,
        dtype: "float64".into(),
        device: "cpu".into(),
        implementation: "linear".into(),
        population: [("sigma".into(), Population::Number(1.))].into(),
    }
}

fn number(name: &str, shape: Vec<usize>) -> Output {
    Output::Continuous(Continuous {
        name: name.into(),
        reference_dtype: "float64".into(),
        candidate_dtype: "float64".into(),
        shape,
        expect_nonfinite: false,
        bound_id: None,
        checks: vec![Check::AccuracyTarget {
            metric: Metric::RelativeL2,
            threshold: 0.5,
            units: "ratio".into(),
        }],
    })
}

fn discrete(name: &str, check: &str, dtype: &str, shape: &[usize]) -> Output {
    Output::Discrete(Discrete {
        name: name.into(),
        check: check.into(),
        declaration: frame(
            b'm',
            &[
                field("dtype", frame(b's', dtype.as_bytes())),
                field("shape", dims(shape)),
            ]
            .concat(),
        ),
        accepted_scopes: vec!["exact".into()],
    })
}

fn flag(name: &str) -> Output {
    discrete(name, "bool@1", "bool", &[2])
}

fn policy(outputs: Vec<Output>) -> Policy {
    Policy::new("p", 1, outputs).unwrap()
}

fn value(evaluator: &str, name: &str, v: f64) -> Observation {
    let t = Tensor::new("float64", vec![1], v.to_le_bytes().to_vec());
    Observation::native(run(evaluator), name, t)
}

fn document(evaluator: &str, name: &str, data: Vec<u8>) -> Observation {
    Observation {
        run: run(evaluator),
        output: name.into(),
        data: Data::Document(data),
    }
}

fn flags(evaluator: &str, name: &str, data: [u8; 2]) -> Observation {
    document(evaluator, name, wire_tensor("bool", &[2], &data))
}

fn judge(
    evaluator: &str,
    p: &Policy,
    r: &[Observation],
    y: &[Observation],
) -> Result<Group, String> {
    let ctx = Context {
        run: run(evaluator),
        evidence: vec![],
    };
    check(r, y, p, &work(), &ctx).map_err(|e| e.to_string())
}

fn refused<T: std::fmt::Debug>(r: Result<T, impl std::fmt::Display>, words: &str) {
    let e = r.expect_err(words).to_string();
    assert!(e.contains(words), "{e}");
}

#[test]
fn a_boolean_output_is_decided_with_its_evidence() {
    let j2 = Revision::J2.evaluator();
    let p = policy(vec![flag("f")]);
    assert_eq!(p.revision(&[]).unwrap(), Revision::J2);
    let r = [flags(&j2, "f", [1, 0])];
    let g = judge(&j2, &p, &r, &r).unwrap();
    assert_eq!(consume(&g, g.required()).status(), "Pass");
    assert_eq!(consume(&[], g.required()).status(), "Unknown");
    assert_eq!(g[0].view().witness(), None);

    let y = [flags(&j2, "f", [1, 1])];
    let g = judge(&j2, &p, &r, &y).unwrap();
    assert_eq!(consume(&g, g.required()).status(), "Fail");
    let v = g[0].view();
    let (shared, own) = v.discrete_snapshot().unwrap();
    assert_eq!(own[0].0, "bool@1");
    assert_eq!(
        v.witness(),
        Some(format!("f:{shared}:{}", own[0].1).as_str())
    );
    assert_eq!(v.witness_record().unwrap().output_index, Some(1));

    // A wire byte above one is no Boolean, and no value is converted.
    for bad in [
        wire_tensor("bool", &[2], &[1, 2]),
        wire_tensor("uint8", &[2], &[1, 0]),
        wire_tensor("bool", &[1], &[1]),
        frame(b'i', &[1]),
    ] {
        let g = judge(&j2, &p, &r, &[document(&j2, "f", bad)]).unwrap();
        assert_eq!(g[0].view().reason(), "Structural(DTypeShapeMismatch)");
        assert_eq!(g[0].view().witness_record().unwrap().output_index, None);
        assert_eq!(consume(&g, g.required()).status(), "Fail");
    }
}

#[test]
fn a_boolean_output_accepts_only_the_exact_scope() {
    for scope in [
        "certified-uncertainty",
        "empirical-uncertainty",
        "structural",
        "none",
    ] {
        let Output::Discrete(mut d) = flag("f") else {
            unreachable!()
        };
        d.accepted_scopes = vec!["exact".into(), scope.into()];
        refused(
            Policy::new("p", 1, vec![Output::Discrete(d)]),
            "Invalid discrete scope",
        );
    }
}

#[test]
fn a_group_that_needs_a_missing_check_never_starts() {
    let p = policy(vec![number("x", vec![1]), flag("f")]);
    let j1 = Revision::J1.evaluator();
    let r = [value(&j1, "x", 1.), flags(&j1, "f", [1, 0])];
    refused(judge(&j1, &p, &r, &r), "Boolean check");
}

#[test]
fn a_run_names_its_judge_with_the_digest_of_the_build() {
    let p = policy(vec![number("x", vec![1])]);
    let attempt = |name: &str| {
        let r = [value(name, "x", 1.)];
        judge(name, &p, &r, &r)
    };
    for r in [Revision::J1, Revision::J2] {
        let g = attempt(&r.evaluator()).unwrap();
        assert_eq!(consume(&g, g.required()).status(), "Pass");

        // Another build, even one digit away, and never a silent change to
        // the build or the revision that is here.
        let digest = r.digest();
        let last = if digest.ends_with('0') { '1' } else { '0' };
        let near = format!("{}{last}", &digest[..63]);
        for other in [
            format!("{r:?}"),
            format!("{r:?}@"),
            format!("{r:?}@{near}"),
            format!("{r:?}@{}", &digest[..63]),
            format!("{} ", r.evaluator()),
            format!("{r:?}@{}", digest.to_uppercase()),
        ] {
            refused(attempt(&other), "JudgeBuildDiffers");
        }
    }
    let swapped = format!("J2@{}", Revision::J1.digest());
    refused(attempt(&swapped), "JudgeBuildDiffers");
    for unnamed in ["v1", "check", "J", "J9", "j1", Revision::J1.digest()] {
        refused(attempt(unnamed), "JudgeNotNamed");
    }
}

#[test]
fn no_receipt_of_another_revision_counts() {
    // The same bytes, once per revision. The Boolean neighbour is left out so
    // that both judges may decide the group at all.
    let p = policy(vec![
        number("x", vec![1]),
        discrete("t", "tokens", "int64", &[1]),
    ]);
    let token = wire_tensor("int64", &[1], &5i64.to_le_bytes());
    let [a, b] = [Revision::J1, Revision::J2].map(|r| {
        let name = r.evaluator();
        let side = [value(&name, "x", 1.), document(&name, "t", token.clone())];
        judge(&name, &p, &side, &side).unwrap()
    });
    for (have, want) in [(&a, &b), (&b, &a)] {
        assert_eq!(consume(have, have.required()).status(), "Pass");
        let d = consume(have, want.required());
        assert_eq!(d.status(), "Unknown");
        for item in d.requirements() {
            assert_eq!(item.reason(), "MissingRequiredEvidence");
        }
        // Nor does one foreign member complete a group.
        let spliced = [have[0].clone(), want[1].clone()];
        assert_eq!(consume(&spliced, want.required()).status(), "Unknown");
    }
    // Decisions agree. The identity of the discrete evidence does not name a
    // judge. The sealed group does.
    for (x, y) in a.iter().zip(b.iter()) {
        let (x, y) = (x.view(), y.view());
        assert_eq!(
            (x.status(), x.reason(), x.scope()),
            (y.status(), y.reason(), y.scope())
        );
        assert_eq!(x.discrete_snapshot(), y.discrete_snapshot());
        if let (Some((root, slots)), Some((other, others))) =
            (x.continuous_binding(), y.continuous_binding())
        {
            assert_ne!(root, other);
            assert!(slots.iter().zip(others).all(|(a, b)| a != b));
        }
    }
}

#[test]
fn the_plan_takes_the_lowest_revision() {
    let reads = |output, shape| Reads { output, shape };
    let token = |shape: &[usize]| discrete("t", "tokens", "int64", shape);
    let pick = || discrete("t", "argmax", "int64", &[21]);
    let numbers = || number("x", vec![4096, 4096]);

    // A large number output alone changes nothing.
    let plan = |outputs, reads: &[Reads<'_>]| policy(outputs).revision(reads);
    assert_eq!(plan(vec![numbers()], &[]).unwrap(), Revision::J1);
    assert_eq!(
        plan(vec![numbers(), token(&[1 << 20])], &[]).unwrap(),
        Revision::J1
    );
    // One Boolean output moves its whole group.
    assert_eq!(
        plan(vec![numbers(), token(&[3]), flag("f")], &[]).unwrap(),
        Revision::J2
    );
    // 21 rows of scores decide, not the 21 chosen tokens.
    let small: &[usize] = &[21, 49_932];
    let large: &[usize] = &[21, 50_257];
    assert_eq!(
        plan(vec![pick()], &[reads("t", small), reads("t", &[])]).unwrap(),
        Revision::J1
    );
    let above = "above 1048576 elements";
    refused(plan(vec![pick()], &[reads("t", large)]), above);
    refused(
        plan(vec![pick()], &[reads("t", small), reads("t", large)]),
        above,
    );
    refused(plan(vec![token(&[(1 << 20) + 1])], &[]), above);
    refused(plan(vec![token(&[1 << 40, 1 << 40])], &[]), above);
    refused(plan(vec![token(&[3])], &[reads("t", large)]), above);
    assert_eq!(
        plan(
            vec![token(&[1 << 40, 0])],
            &[reads("t", &[usize::MAX, 0, 9])]
        )
        .unwrap(),
        Revision::J1
    );

    refused(plan(vec![pick()], &[]), "List the reference scores");
    refused(
        plan(vec![token(&[3])], &[reads("z", small)]),
        "List tensors only",
    );
    refused(
        plan(vec![numbers(), token(&[3])], &[reads("x", small)]),
        "List tensors only",
    );
}
