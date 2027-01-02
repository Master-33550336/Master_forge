//! One seal and one comparison for a whole group, against J1, which repeats
//! both for every output.
use forge_decision as j1;
use forge_decision_j2::{
    continuous::{Observation, Outcome, seal},
    gate::{CR, Key, Receipt, Request, consume},
    seal::Group,
    wire::Value as V,
};
use serde_json::Value as J;

struct Numbers(u64);
impl Numbers {
    fn below(&mut self, n: u64) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((self.0 >> 33) % n) as usize
    }
    fn one_in(&mut self, n: u64) -> bool {
        self.below(n) == 0
    }
}

fn key(w: usize) -> Key {
    Key {
        pi: "p".into(),
        s: "s".into(),
        w: w.into(),
    }
}
fn text(s: &str) -> V {
    V::Text(s.into())
}

#[test]
fn every_delivery_gets_the_answer_of_the_first_judge() {
    let mut n = Numbers(7);
    let hash = |i: usize| format!("{i:064x}");
    let mut seen = std::collections::BTreeMap::<String, usize>::new();
    for _ in 0..60_000 {
        let size = 1 + n.below(4);
        let names: Vec<String> = (0..size).map(|i| format!("o{i}")).collect();
        let binding = |n: &mut Numbers| {
            let root = if n.one_in(40) {
                "bad".into()
            } else {
                hash(usize::from(n.one_in(40)))
            };
            let slots = (0..if n.one_in(60) { 3 } else { 4 })
                .map(|j| hash(10 + j + 10 * usize::from(n.one_in(25))))
                .collect();
            (root, slots)
        };
        let mut requests = vec![];
        for o in &names {
            for check in CR {
                if n.one_in(2) {
                    continue;
                }
                let mut group = names.clone();
                if n.one_in(50) {
                    group.pop();
                }
                if n.one_in(50) {
                    group.push(o.clone());
                }
                requests.push(Request {
                    key: key(usize::from(n.one_in(40))),
                    o: o.clone(),
                    check: check.into(),
                    scopes: vec!["exact-replay".into(), "tested-inputs".into()],
                    group,
                    committed: (!n.one_in(50)).then(|| binding(&mut n)),
                });
            }
        }
        let mut receipts = vec![];
        for q in &requests {
            for _ in 0..[1, 1, 1, 1, 0, 2][n.below(6)] {
                let (status, scope) = [
                    ("Proven", "exact-replay"),
                    ("EmpiricallyValidated", "tested-inputs"),
                    ("Disproven", "tested-inputs"),
                    ("Fail", "structural"),
                    ("Inconclusive", "none"),
                ][n.below(14).min(4)];
                receipts.push(Receipt {
                    key: key(usize::from(n.one_in(40))),
                    o: q.o.clone(),
                    check: q.check.clone(),
                    current: [None, None, Some(true), Some(false)][n.below(30).min(3) * n.below(2)],
                    status: status.into(),
                    reason: format!("r{}", n.below(3)).into(),
                    scope: scope.into(),
                    witness_ref: J::Null,
                    record: None,
                    binding: (!n.one_in(50)).then(|| binding(&mut n)),
                });
            }
        }
        for _ in 0..receipts.len() {
            let (a, b) = (
                n.below(receipts.len() as u64),
                n.below(receipts.len() as u64),
            );
            receipts.swap(a, b);
        }
        let refs: Vec<_> = receipts.iter().collect();
        let outputs: Vec<(String, String)> = (names.iter())
            .map(|o| (o.clone(), "continuous".into()))
            .collect();
        let (status, got) = consume(&refs, &requests, &outputs);
        let (want_status, want) = j1::gate::consume(&refs, &requests, &outputs);
        assert_eq!((status, got.len()), (want_status, want.len()));
        for (a, b) in got.iter().zip(&want) {
            assert_eq!(a.vote, b.vote);
            let ids = |d: &[&Receipt]| d.iter().map(|r| std::ptr::from_ref(*r)).collect::<Vec<_>>();
            assert_eq!(ids(&a.members), ids(&b.members));
            *seen
                .entry(format!("{} {}", a.vote.0, a.vote.1))
                .or_default() += 1;
        }
    }
    for why in [
        "Unknown MissingRequiredEvidence",
        "Unknown ConflictingReceipts",
        "Unknown no calibrated policy for scope",
        "Pass r0",
        "Fail r0",
    ] {
        assert!(seen.get(why).is_some_and(|&n| n > 100), "{why}: {seen:?}");
    }
}

#[test]
fn the_group_is_sealed_as_by_the_first_judge() {
    let raw = |words: &[f32]| {
        V::List(vec![
            text("float32"),
            V::List(vec![V::Int(words.len().into())]),
            V::Bytes(words.iter().flat_map(|w| w.to_le_bytes()).collect()),
        ])
    };
    let row = |name: &str, r: &[f32], y: &[f32]| {
        V::List(vec![
            text(name),
            text("float32"),
            text("float32"),
            V::List(vec![V::Int(2.into())]),
            V::Bool(false),
            raw(r),
            raw(y),
            V::Null,
            V::Null,
        ])
    };
    let all = vec![
        row("a", &[1., 2.], &[1., 2.]),
        row("b", &[1., f32::NAN], &[1., 2.]),
        row("c", &[1., 2.], &[1., 2., 3.]),
        row("d", &[1., 2.], &[1., f32::INFINITY]),
    ];
    let context = V::List(vec![text("run"), V::Int(3.into())]);
    let evidence = V::List(vec![V::Null, text("x"), V::Bool(true), V::Int(1.into())]);
    let rows = V::List(all.clone());
    let group = Group::new(&context, &rows).unwrap();
    let locals = || {
        CR.iter()
            .map(|check| Outcome {
                check: (*check).into(),
                status: "Proven".into(),
                reason: "ExactReplay".into(),
                scope: "exact-replay".into(),
                witness: J::Null,
            })
            .collect::<Vec<_>>()
    };
    let shown = |rs: Vec<Receipt>| rs.iter().map(|r| format!("{r:?}")).collect::<Vec<_>>();
    for (name, row) in ["a", "b", "c", "d"].into_iter().zip(&all) {
        assert_eq!(
            group.seal(name, &evidence),
            seal(&context, &rows, name, &evidence)
        );
        let whole = Observation {
            context: &context,
            rows: &rows,
            output: name,
            evidence: &evidence,
            key: key(0),
        };
        let got = group.emit(row, name, &evidence, key(0), locals()).unwrap();
        assert_eq!(shown(got), shown(whole.emit(locals()).unwrap()));
    }
    // What J1 refuses to seal is refused here too.
    for bad in [V::X, V::List(vec![V::X])] {
        assert!(seal(&bad, &rows, "a", &evidence).is_err());
        assert!(Group::new(&bad, &rows).is_err());
        assert!(seal(&context, &bad, "a", &evidence).is_err());
        assert!(Group::new(&context, &bad).is_err());
        assert!(seal(&context, &rows, "a", &bad).is_err());
        assert!(group.seal("a", &bad).is_err());
    }
    assert!(group.seal("a", &V::List(vec![V::Null; 3])).is_err());
}
