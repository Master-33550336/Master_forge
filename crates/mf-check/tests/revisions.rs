#![forbid(unsafe_code)]
//! One judge revision for a whole group, chosen before the run.

use mf_check::*;
use mf_types::records::{CutManifest, RowRange, policy_id};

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
    for r in [Revision::J1, Revision::J2, Revision::J3] {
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
    for (name, other) in [("J2", Revision::J1), ("J3", Revision::J2)] {
        let swapped = format!("{name}@{}", other.digest());
        refused(attempt(&swapped), "JudgeBuildDiffers");
    }
    for unnamed in ["v1", "check", "J", "J9", "j1", Revision::J1.digest()] {
        refused(attempt(unnamed), "JudgeNotNamed");
    }
}

#[test]
fn no_receipt_of_another_revision_counts() {
    // The same bytes under every revision. A Boolean neighbour is left out so
    // that the first judge may decide the group at all.
    let p = policy(vec![
        number("x", vec![1]),
        discrete("t", "tokens", "int64", &[1]),
    ]);
    let token = wire_tensor("int64", &[1], &5i64.to_le_bytes());
    let groups = [Revision::J1, Revision::J2, Revision::J3].map(|r| {
        let name = r.evaluator();
        let side = [value(&name, "x", 1.), document(&name, "t", token.clone())];
        judge(&name, &p, &side, &side).unwrap()
    });
    for (i, want) in groups.iter().enumerate() {
        assert_eq!(consume(want, want.required()).status(), "Pass");
        for (j, have) in groups.iter().enumerate() {
            if i == j {
                continue;
            }
            let d = consume(have, want.required());
            assert_eq!(d.status(), "Unknown");
            for item in d.requirements() {
                assert_eq!(item.reason(), "MissingRequiredEvidence");
            }
            // Nor does one foreign member complete a group.
            let spliced = [have[0].clone(), want[1].clone()];
            assert_eq!(consume(&spliced, want.required()).status(), "Unknown");
            // Decisions agree. The identity of the discrete evidence does not
            // name a judge. The sealed group does.
            for (x, y) in have.iter().zip(want.iter()) {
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
    for (outputs, listed) in [
        (vec![pick()], vec![reads("t", large)]),
        (vec![pick()], vec![reads("t", small), reads("t", large)]),
        (vec![flag("f"), token(&[3])], vec![reads("t", large)]),
        (vec![token(&[(1 << 20) + 1]), flag("f")], vec![]),
        (vec![token(&[1 << 40, 1 << 40])], vec![]),
    ] {
        assert_eq!(plan(outputs, &listed).unwrap(), Revision::J3);
    }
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

fn cut(output: &str, rows: &[usize]) -> Cuts {
    let mut from = 0;
    let ranges = rows
        .iter()
        .map(|n| {
            from += n;
            from - n..from
        })
        .collect();
    Cuts {
        output: output.into(),
        ranges,
    }
}

const ROWS: usize = 21;
const WORDS: usize = 50_257;

/// A word choice over a large table beside a flag, two IDs and a number.
struct Mixed {
    policy: Policy,
    context: Context,
    reference: Vec<Observation>,
}

impl Mixed {
    fn outputs() -> Vec<Output> {
        let mut best = discrete("best", "argmax", "int64", &[ROWS]);
        if let Output::Discrete(d) = &mut best {
            // A changed choice without a certificate has only this scope.
            d.accepted_scopes.push("empirical-uncertainty".into());
        }
        vec![
            number("x", vec![1]),
            best,
            flag("f"),
            discrete("t", "tokens", "int64", &[2]),
        ]
    }
    fn new() -> Self {
        let j3 = Revision::J3.evaluator();
        let policy = policy(Self::outputs());
        let mut scores = vec![0u8; ROWS * WORDS * 4];
        for row in 0..ROWS {
            for (word, score) in [(row, 3f32), (row + 1, 2.)] {
                let at = (row * WORDS + word) * 4;
                scores[at..at + 4].copy_from_slice(&score.to_le_bytes());
            }
        }
        let record = frame(
            b'm',
            &[
                field("allow", frame(b'i', &[0])),
                field(
                    "ref_logits",
                    wire_tensor("float32", &[ROWS, WORDS], &scores),
                ),
            ]
            .concat(),
        );
        let mut evidence = Evidence::new(run(&j3), "best");
        evidence.records = vec![record];
        let ids: Vec<u8> = (0..ROWS as i64).flat_map(i64::to_le_bytes).collect();
        let reference = vec![
            value(&j3, "x", 1.),
            document(&j3, "best", wire_tensor("int64", &[ROWS], &ids)),
            flags(&j3, "f", [1, 0]),
            document(&j3, "t", wire_tensor("int64", &[2], &[7; 16])),
        ];
        let context = Context {
            run: run(&j3),
            evidence: vec![evidence],
        };
        Self {
            policy,
            context,
            reference,
        }
    }
    fn judge(&self, y: &[Observation], cuts: &[Cuts]) -> Result<Group, String> {
        check_rows(
            &self.reference,
            y,
            &self.policy,
            &work(),
            &self.context,
            cuts,
        )
        .map_err(|e| e.to_string())
    }
}

#[test]
fn a_large_choice_and_its_neighbours_are_one_group() {
    let m = Mixed::new();
    let table = [ROWS, WORDS];
    let reads = [Reads {
        output: "best",
        shape: &table,
    }];
    assert_eq!(m.policy.revision(&reads).unwrap(), Revision::J3);

    let mut wrong = m.reference.clone();
    let mut ids: Vec<i64> = (0..ROWS as i64).collect();
    ids[20] += 1;
    let ids: Vec<u8> = ids.into_iter().flat_map(i64::to_le_bytes).collect();
    wrong[1].data = Data::Document(wire_tensor("int64", &[ROWS], &ids));

    for (y, verdict, at) in [(&m.reference, "Pass", None), (&wrong, "Fail", Some(20))] {
        let groups = [&[10, 11][..], &[11, 10], &[20, 1], &[1; ROWS]]
            .map(|rows| m.judge(y, &[cut("best", rows)]).unwrap());
        for g in &groups {
            // One receipt for each output and check, in declared order.
            let order: Vec<_> = g.iter().map(|r| r.view().output()).collect();
            assert_eq!(order, ["x", "best", "f", "t"]);
            assert_eq!(consume(g, g.required()).status(), verdict);
            let witness = g[1].view().witness_record().and_then(|w| w.output_index);
            assert_eq!(witness, at);
            // No cut changes an identity, and each group takes the receipts
            // of the same run whatever its cuts were.
            for (a, b) in g.iter().zip(groups[0].iter()) {
                let (a, b) = (a.view(), b.view());
                assert_eq!(a.discrete_snapshot(), b.discrete_snapshot());
                assert_eq!(a.continuous_binding(), b.continuous_binding());
                assert_eq!(a.witness(), b.witness());
                assert_eq!((a.reason(), a.scope()), (b.reason(), b.scope()));
            }
            assert_eq!(consume(g, groups[0].required()).status(), verdict);
        }
    }
}

/// An uncut neighbour with the wrong layout keeps the answer of J1, however
/// large it is, and every other output of the group is still decided.
#[test]
fn a_large_neighbour_of_the_wrong_layout_keeps_its_answer() {
    let (j2, j3) = (Revision::J2.evaluator(), Revision::J3.evaluator());
    let n = (1usize << 20) + 1;
    let scores = || wire_tensor("float32", &[ROWS, WORDS], &vec![0; ROWS * WORDS * 4]);
    let long = || wire_tensor("int32", &[n], &vec![0; n * 4]);
    let bytes = || wire_tensor("int8", &[n], &vec![0; n]);
    let large = Mixed::new();
    let mut small = Mixed::new();
    small.reference.remove(1);
    small.context.evidence.clear();
    let small_outputs = || {
        let mut all = Mixed::outputs();
        all.remove(1);
        all
    };
    for (i, (check, wrong)) in [
        ("tokens", scores()),
        ("tokens", long()),
        ("tokens", bytes()),
        ("bool@1", scores()),
        ("bool@1", bytes()),
    ]
    .into_iter()
    .enumerate()
    {
        let (dtype, size) = match check {
            "tokens" => ("int32", 4),
            _ => ("bool", 1),
        };
        let good = wire_tensor(dtype, &[ROWS], &vec![0; ROWS * size]);
        let output = || discrete("n", check, dtype, &[ROWS]);
        for (r, y, want) in [
            (
                &good,
                &wrong,
                ("Fail", "Structural(DTypeShapeMismatch)", "structural"),
            ),
            (&wrong, &good, ("Inconclusive", "ReferenceInvalid", "none")),
        ] {
            // The judge before J3 answers the neighbour alone.
            let side = |v: &Vec<u8>| [document(&j2, "n", v.clone())];
            let before = judge(&j2, &policy(vec![output()]), &side(r), &side(y)).unwrap();
            let before = before[0].view();

            let decide = |m: &Mixed, mut outputs: Vec<Output>, cuts: &[Cuts]| {
                let add = |v: &Vec<u8>| {
                    let mut all = m.reference.clone();
                    all.push(document(&j3, "n", v.clone()));
                    all
                };
                outputs.push(output());
                let p = policy(outputs);
                let g = check_rows(&add(r), &add(y), &p, &work(), &m.context, cuts).unwrap();
                assert_eq!(g.len(), m.reference.len() + 1);
                let (now, others) = g.split_last().unwrap();
                for x in others {
                    let status = x.view().status();
                    assert!(
                        ["Pass", "EmpiricallyValidated"].contains(&status),
                        "{status}"
                    );
                }
                for v in [before, now.view()] {
                    assert_eq!(
                        (v.status(), v.reason(), v.scope()),
                        want,
                        "{check} {cuts:?}"
                    );
                }
                assert_eq!(now.view().discrete_snapshot(), before.discrete_snapshot());
            };
            if i == 0 {
                decide(&large, Mixed::outputs(), &[cut("best", &[10, 11])]);
            }
            // Without cuts of its own, as one part, and as two.
            for own in [&[][..], &[ROWS], &[10, 11]] {
                let mut cuts = vec![cut("t", &[1, 1])];
                cuts.extend((!own.is_empty()).then(|| cut("n", own)));
                decide(&small, small_outputs(), &cuts);
            }
        }
    }
}

#[test]
fn row_cuts_are_refused_unless_they_cover_the_output() {
    let m = Mixed::new();
    let y = &m.reference;
    refused(m.judge(y, &[]), "Give the rows of every captured part");
    for rows in [&[][..], &[10, 10], &[10, 12], &[10, 0, 11]] {
        refused(m.judge(y, &[cut("best", rows)]), "do not cover the output");
    }
    refused(m.judge(y, &[cut("best", &[21])]), "Cut it into fewer rows");
    let good = || cut("best", &[10, 11]);
    for cuts in [
        vec![good(), good()],
        vec![good(), cut("x", &[1])],
        vec![good(), cut("other", &[1])],
    ] {
        refused(m.judge(y, &cuts), "once for each output");
    }
    // A forced cut of a small output is legal under J3 and changes nothing.
    let a = m.judge(y, &[good()]).unwrap();
    let b = m.judge(y, &[good(), cut("t", &[1, 1]), cut("f", &[1, 1])]);
    let b = b.unwrap();
    assert_eq!(consume(&b, a.required()).status(), "Pass");

    // The judges before it know no cuts and keep their refusal of the size.
    for r in [Revision::J1, Revision::J2] {
        let name = r.evaluator();
        let p = policy(vec![discrete("best", "argmax", "int64", &[ROWS])]);
        let mut side = vec![m.reference[1].clone()];
        side[0].run = run(&name);
        let mut ctx = m.context.clone();
        ctx.run = run(&name);
        ctx.evidence[0].run = run(&name);
        refused(
            check_rows(&side, &side, &p, &work(), &ctx, &[good()]),
            "Only judge revision J3",
        );
        let g = check(&side, &side, &p, &work(), &ctx).unwrap();
        assert_eq!(g[0].view().reason(), "InvalidPolicy(ref_logits)");
        assert_eq!(consume(&g, g.required()).status(), "Unknown");
    }
}

#[test]
fn a_swapped_list_of_cuts_holds_both_entries() {
    let binding = |id: &str| {
        let outputs = vec![discrete("best", "argmax", "int64", &[ROWS])];
        Policy::new(id, 1, outputs).unwrap().binding()
    };
    let list = |id: &str, rows: &[u64]| cut_manifest(binding(id), [7; 32], 1, "best", rows);
    let (a, b) = (
        list("strict", &[10, 11]).unwrap(),
        list("loose", &[11, 10]).unwrap(),
    );
    let again = list("strict", &[10, 11]).unwrap();
    assert_eq!(verify_cuts(&a, &again), Ok(()));
    assert_eq!(verify_cuts(&a, &b), Err(OriginMissing));
    assert_eq!(verify_cuts(&b, &a), Err(OriginMissing));
    assert!(
        OriginMissing
            .to_string()
            .starts_with("OriginMissing(cut manifest)")
    );
    // Every field counts alone.
    let all: [fn(&mut CutManifest); 7] = [
        |m| m.policy.id.push('x'),
        |m| m.policy.version += 1,
        |m| m.policy.hash[31] ^= 1,
        |m| m.run[0] ^= 1,
        |m| m.attempt += 1,
        |m| m.output.push('x'),
        |m| m.ranges = vec![RowRange { start: 0, end: 21 }],
    ];
    for change in all {
        let mut other = a.clone();
        change(&mut other);
        assert_eq!(verify_cuts(&other, &a), Err(OriginMissing));
    }
    // An output without rows has an empty list. An empty part is none.
    let none = list("strict", &[0]).unwrap();
    assert!(none.ranges.is_empty());
    for rows in [&[0, 1][..], &[1, 0], &[u64::MAX, 1]] {
        assert!(list("a", rows).is_none());
    }
    // The stored record gives back every list that is made here.
    for m in [a, b, none] {
        let stored = m.encode(4096, 8).unwrap();
        let read = CutManifest::decode(&stored, 4096, 8).unwrap();
        assert_eq!(verify_cuts(&read, &m), Ok(()));
    }
}

/// The first changed element of a cut output is the one of the whole output.
#[test]
fn a_cut_keeps_the_position_of_the_first_failure() {
    let j3 = Revision::J3.evaluator();
    let scores: Vec<u8> = [4f32, 3., 2., 1.]
        .iter()
        .flat_map(|x| x.to_le_bytes())
        .collect::<Vec<_>>()
        .repeat(3);
    let record = |ordered: u8| {
        frame(
            b'm',
            &[
                field("allow", frame(b'i', &[0])),
                field("k", frame(b'i', &[2])),
                field("ordered", frame(b'b', &[ordered])),
                field("ref_logits", wire_tensor("float32", &[3, 4], &scores)),
            ]
            .concat(),
        )
    };
    let p = policy(vec![discrete("k", "topk", "int64", &[3, 2])]);
    let side = |ids: [i64; 6]| {
        let data: Vec<u8> = ids.into_iter().flat_map(i64::to_le_bytes).collect();
        [document(&j3, "k", wire_tensor("int64", &[3, 2], &data))]
    };
    let r = side([0, 1, 0, 1, 0, 1]);
    let mut failures = 0;
    for ordered in [0, 1] {
        let mut evidence = Evidence::new(run(&j3), "k");
        evidence.records = vec![record(ordered)];
        let ctx = Context {
            run: run(&j3),
            evidence: vec![evidence],
        };
        for case in 0..5usize.pow(4) {
            // Rows two and three take every pair of IDs from 0 to 4.
            let id = |i: u32| (case / 5usize.pow(i) % 5) as i64;
            let y = side([0, 1, id(0), id(1), id(2), id(3)]);
            let whole = check(&r, &y, &p, &work(), &ctx).unwrap();
            let want = whole[0].view();
            failures += usize::from(want.status() == "Fail");
            for rows in [&[1, 2][..], &[2, 1], &[1, 1, 1], &[3]] {
                let g = check_rows(&r, &y, &p, &work(), &ctx, &[cut("k", rows)]).unwrap();
                let v = g[0].view();
                assert_eq!(
                    (v.status(), v.reason(), v.scope(), v.witness()),
                    (want.status(), want.reason(), want.scope(), want.witness())
                );
                assert_eq!(v.discrete_snapshot(), want.discrete_snapshot());
                let at = |v: ReceiptView<'_>| v.witness_record().map(|w| w.output_index);
                assert_eq!(at(v), at(want), "{case} {rows:?}");
            }
        }
    }
    assert!(failures > 1000);
}

/// One small policy and every single change of it.
fn definitions() -> Vec<Vec<u8>> {
    let base = || {
        let d = |name| match discrete(name, "tokens", "int8", &[3]) {
            Output::Discrete(d) => d,
            Output::Continuous(_) => unreachable!(),
        };
        let c = Continuous {
            name: "x".into(),
            reference_dtype: "float64".into(),
            candidate_dtype: "float32".into(),
            shape: vec![2],
            expect_nonfinite: false,
            bound_id: None,
            checks: vec![Check::AccuracyTarget {
                metric: Metric::AbsoluteL2,
                threshold: 0.5,
                units: "u".into(),
            }],
        };
        (c, d("t"), d("z"))
    };
    let make = |id: &str, version, (c, t, z): (Continuous, Discrete, Discrete)| {
        let outputs = vec![
            Output::Continuous(c),
            Output::Discrete(t),
            Output::Discrete(z),
        ];
        Policy::new(id, version, outputs).unwrap().definition()
    };
    let number = |change: fn(&mut Continuous)| {
        let mut all = base();
        change(&mut all.0);
        make("p", 200, all)
    };
    let ids = |change: fn(&mut Discrete)| {
        let mut all = base();
        change(&mut all.1);
        make("p", 200, all)
    };
    let target = |metric, threshold, units: &str| {
        let mut all = base();
        all.0.checks = vec![Check::AccuracyTarget {
            metric,
            threshold,
            units: units.into(),
        }];
        make("p", 200, all)
    };
    let screen = |id: &str, threshold, joint, device: &str| {
        let mut all = base();
        all.0.checks = vec![Check::EmpiricalScreen {
            calibration: Calibration {
                id: id.into(),
                workload: Workload {
                    device: device.into(),
                    ..work()
                },
                threshold,
            },
            joint,
        }];
        make("p", 200, all)
    };
    let (c, t, z) = base();
    vec![
        make("p", 200, base()),
        make("q", 200, base()),
        make("p", 201, base()),
        make("p", 200, (c, z, t)),
        number(|c| c.name = "y".into()),
        number(|c| c.reference_dtype = "float32".into()),
        number(|c| c.candidate_dtype = "float64".into()),
        number(|c| c.shape = vec![1, 2]),
        number(|c| c.expect_nonfinite = true),
        number(|c| c.bound_id = Some("b".into())),
        number(|c| c.checks.push(Check::WithinCertifiedBound)),
        number(|c| {
            c.checks = vec![Check::ScheduleConformance {
                schedule: "s".into(),
            }]
        }),
        target(Metric::RelativeL2, 0.5, "u"),
        target(Metric::AbsoluteL2, 0.25, "u"),
        target(Metric::AbsoluteL2, 0.5, "v"),
        screen("k", 0.5, false, "cpu"),
        screen("l", 0.5, false, "cpu"),
        screen("k", 0.25, false, "cpu"),
        screen("k", 0.5, true, "cpu"),
        screen("k", 0.5, false, "mps"),
        ids(|d| d.name = "s".into()),
        ids(|d| d.check = "argmax".into()),
        ids(|d| d.declaration = vec![]),
        ids(|d| d.accepted_scopes = vec![]),
    ]
}

#[test]
fn a_policy_has_one_definition() {
    let all = definitions();
    assert_eq!(all, definitions());
    let different: std::collections::BTreeSet<_> = all.iter().collect();
    assert_eq!(different.len(), all.len());

    // The same bytes framed here, field by field.
    let text = |s: &str| frame(b's', s.as_bytes());
    let list = |parts: &[Vec<u8>]| frame(b'l', &parts.concat());
    let ids = |name: &str| {
        let declaration = [field("dtype", text("int8")), field("shape", dims(&[3]))];
        list(&[
            text(name),
            text("tokens"),
            frame(b'y', &frame(b'm', &declaration.concat())),
            list(&[text("exact")]),
        ])
    };
    let criterion = [
        text("AbsoluteL2"),
        frame(b'y', &0.5f64.to_le_bytes()),
        text("u"),
    ];
    let number = list(&[
        text("x"),
        text("float64"),
        text("float32"),
        dims(&[2]),
        frame(b'b', &[0]),
        frame(b'n', &[]),
        list(&[list(&[text("AccuracyTarget"), list(&criterion)])]),
    ]);
    let outputs = list(&[number, ids("t"), ids("z")]);
    let version = frame(b'i', &[0, 200]);
    assert_eq!(all[0], list(&[text("p"), version, outputs]));
}

/// The checker and the contract agree on the identity of one real policy.
/// Its version 200 has a byte that the text in the key spells as two.
#[test]
fn a_policy_is_bound_by_its_raw_definition() {
    let hex = |bytes: &[u8]| -> String { bytes.iter().map(|b| format!("{b:02x}")).collect() };
    let policy = Policy::new("p", 200, vec![discrete("t", "tokens", "int8", &[3])]).unwrap();
    let (raw, bound) = (policy.definition(), policy.binding());
    assert_eq!((bound.id.as_str(), bound.version), ("p", 200));
    assert_eq!(bound.hash, policy_id(&raw));
    let text: String = raw.iter().copied().map(char::from).collect();
    assert_ne!(bound.hash, policy_id(text.as_bytes()));

    // The independent vectors were made from this definition.
    let raw = &definitions()[0];
    let vectors = include_str!("../../../schemas/contracts/vectors/policy-id.jsonl");
    let row = vectors.lines().find(|l| l.contains(&hex(raw))).unwrap();
    assert!(row.contains(&format!("\"policy_id\":\"{}\"", hex(&policy_id(raw)))));
}
