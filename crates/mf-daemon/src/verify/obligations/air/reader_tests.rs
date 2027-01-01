use super::*;
use mf_air::{Arena, Control, Op};

fn read(b: &AirBuilder, root: usize) -> Node {
    let mut arena = Arena::default();
    let root = arena.intern(b, root).unwrap();
    from_air(&arena.read(root).unwrap()).unwrap()
}

fn binary(same: bool) {
    let mut b = AirBuilder::new();
    let ty = Type::f32([Dim::Lit(4)]);
    let x = b.op(Op::builtin("input", ty.clone(), 0), &[]);
    let y = if same {
        x
    } else {
        b.op(Op::builtin("input", ty.clone(), 1), &[])
    };
    let z = b.op(Op::builtin("add", ty, 0), &[x, y]);
    let n = read(&b, z);
    let mut db = Contracts::default();
    let mut c = Contract::standard(false);
    c.clauses.insert(Clause::Gradient("out".into()));
    let id = db.put_contract(c).unwrap();
    db.attach(n.subject(), id).unwrap();
    let g = obligations(&n, &db, Preset::Balanced).unwrap();
    assert!(g.checks.contains_key(&format!("n{z}.out/gradient")));
    assert!(!g.checks.keys().any(|k| k.ends_with("/ContractMissing")));
    assert_eq!(n.children().len(), 2);
    assert_eq!(n.children()[0].id(), "n0");
    assert_eq!(n.children()[1].id(), format!("n{y}"));
}
#[test]
fn same_operand() {
    binary(true);
}
#[test]
fn different_operands() {
    binary(false);
}

#[test]
fn scan_issues_step_and_carry_checks() {
    let mut b = AirBuilder::new();
    let t = Type::f32([Dim::Lit(1)]);
    let p = b.op(Op::builtin("param", t.clone(), 0), &[]);
    let body = b.region(&[t.clone(), t.clone()], &[p]);
    let x = b.op(Op::builtin("input", t, 0), &[]);
    let xs = b.op(Op::builtin("input", Type::f32([Dim::Lit(3)]), 1), &[]);
    let scan = b.apply(
        Op::builtin("scan", Type::f32([Dim::Lit(u32::MAX)]), 0),
        &[body],
        &[x, xs],
    );
    let n = read(&b, scan);
    assert!(matches!(n.kind, Kind::Scan { steps: 3, .. }));
    let g = generate(&n).unwrap();
    for check in ["n4/termination_step", "n4.state/carry", "n4.state/reset"] {
        assert!(g.checks.contains_key(check), "{check}");
    }
}

#[test]
fn cond_retains_the_unknown_arm() {
    let mut b = AirBuilder::new();
    let t = Type::f32([]);
    let a = b.op(Op::builtin("param", t.clone(), 0), &[]);
    let yes = b.region(std::slice::from_ref(&t), &[a]);
    let p = b.op(Op::builtin("param", t.clone(), 0), &[]);
    let mut ext = Op::builtin("example.rule", t.clone(), 0);
    ext.external = true;
    ext.def.external_outputs = Some(1);
    ext.def.rule = "(f32[])->(f32[]) elementwise".into();
    let z = b.op(ext, &[p]);
    let no = b.region(std::slice::from_ref(&t), &[z]);
    let flag = b.op(Op::builtin("const", Type::boolean(), 1), &[]);
    let x = b.op(Op::builtin("input", t.clone(), 0), &[]);
    let mut op = Op::builtin("cond", t, 0);
    op.control = Some(Control::Cond);
    let i = b.apply(op, &[yes, no], &[flag, x]);
    let n = read(&b, i);
    assert_eq!(n.kind, Kind::Cond);
    let g = generate(&n).unwrap();
    assert!(g.checks.contains_key("n7/termination_test"));
    assert!(!g.checks["n7/termination_test"].premises);
    assert_eq!(
        g.checks
            .keys()
            .filter(|s| s.ends_with("/ContractMissing"))
            .collect::<Vec<_>>(),
        ["n3/ContractMissing"]
    );
}

fn nested(levels: usize) -> (AirBuilder, usize) {
    let mut b = AirBuilder::new();
    let t = Type::f32([Dim::Lit(1)]);
    let mut body = None;
    for level in 0..=levels {
        let top = level == levels;
        let mut x = b.op(
            Op::builtin(if top { "input" } else { "param" }, t.clone(), 0),
            &[],
        );
        if let Some(r) = body {
            x = b.apply(Op::builtin("call", t.clone(), 0), &[r], &[x]);
        }
        body = Some(b.region(if top { &[] } else { std::slice::from_ref(&t) }, &[x]));
    }
    (b, body.unwrap())
}
#[test]
fn region_limit() {
    let (b, r) = nested(64);
    assert!(generate(&read(&b, r)).is_ok());
}
#[test]
fn region_over_limit() {
    let (b, r) = nested(65);
    assert_eq!(
        Arena::default().intern(&b, r),
        Err(mf_air::Error::RegionDepth)
    );
}

#[test]
fn six_attention_blocks() {
    for len in [Dim::Lit(8), Dim::Var("T".into())] {
        let (b, r) = attention::stack(6, len);
        assert_eq!(b.rows().len(), 242);
        let n = read(&b, r);
        let g = generate(&n).unwrap();
        assert!(!g.checks.keys().any(|k| k.ends_with("/ContractMissing")));
    }
}

#[test]
fn repeated_edges_do_not_expand_the_design() {
    let mut b = AirBuilder::new();
    let t = Type::f32([Dim::Lit(4)]);
    let mut x = b.op(Op::builtin("input", t.clone(), 0), &[]);
    for _ in 0..512 {
        x = b.op(Op::builtin("add", t.clone(), 0), &[x, x]);
    }
    let n = read(&b, x);
    let g = generate(&n).unwrap();
    assert_eq!(
        g.checks.keys().filter(|k| k.ends_with("/shape")).count(),
        513
    );
    assert_eq!(
        g.checks.keys().filter(|k| k.contains("/use.")).count(),
        1024
    );
    assert_ne!(g.key("n512/use.0"), g.key("n512/use.1"));
}

#[test]
fn gradient_without_explicit_shape_preserves_builtin_duty() {
    let mut b = AirBuilder::new();
    let t = Type::f32([Dim::Lit(4)]);
    let x = b.op(Op::builtin("input", t.clone(), 0), &[]);
    let y = b.op(Op::builtin("add", t, 0), &[x, x]);
    let n = read(&b, y);
    let mut c = Contract::default();
    c.clauses.insert(Clause::Gradient("out".into()));
    let mut db = Contracts::default();
    let key = db.put_contract(c).unwrap();
    db.attach(n.subject(), key).unwrap();
    let g = obligations(&n, &db, Preset::Balanced).unwrap();
    assert!(g.checks.contains_key("n1.out/gradient"));
    assert!(g.checks.contains_key("n1/shape"));
    assert!(!g.checks.keys().any(|k| k.ends_with("/ContractMissing")));
}

#[test]
fn conditional_preserves_previously_attached_subject() {
    let mut b = AirBuilder::new();
    let t = Type::f32([]);
    let x = b.op(Op::builtin("input", t.clone(), 0), &[]);
    let add = b.op(Op::builtin("add", t.clone(), 0), &[x, x]);
    let mut db = Contracts::default();
    let mut c = Contract::default();
    c.clauses.insert(Clause::Gradient("out".into()));
    let key = db.put_contract(c).unwrap();
    let subject = read(&b, add).subject();
    db.attach(subject.clone(), key).unwrap();
    let p = b.op(Op::builtin("param", t.clone(), 0), &[]);
    let r = b.region(std::slice::from_ref(&t), &[p]);
    let flag = b.op(Op::builtin("const", Type::boolean(), 1), &[]);
    let mut op = Op::builtin("cond", t, 0);
    op.control = Some(Control::Cond);
    let i = b.apply(op, &[r, r], &[flag, add]);
    let n = read(&b, i);
    let arg = n.children().last().unwrap();
    assert_eq!(arg.subject(), subject);
    let g = obligations(&n, &db, Preset::Balanced).unwrap();
    let id = format!("{}.out/gradient", arg.id());
    assert!(g.checks.contains_key(&id));
    assert!(g.binding(&id).is_none());
}

fn typed_scan(reverse: bool, name: &str) -> Node {
    let mut b = AirBuilder::new();
    let t = Type::f32([]);
    let p = b.op(Op::builtin("param", t.clone(), 0), &[]);
    let y = b.op(Op::builtin(name, t.clone(), 0), &[p]);
    let body = b.region(&[t.clone(), t.clone()], &[y]);
    let x = b.op(Op::builtin("input", t.clone(), 0), &[]);
    let xs = b.op(Op::builtin("input", Type::f32([Dim::Lit(2)]), 1), &[]);
    let mut op = Op::builtin("scan", t, 0);
    op.control = Some(Control::Scan {
        steps: Dim::Lit(2),
        axis: 0,
        reverse,
        carry: 1,
    });
    let i = b.apply(op, &[body], &[x, xs]);
    read(&b, i)
}

#[test]
fn unbound_control_never_dispatches_or_inherits_history() {
    let mut g = generate(&typed_scan(false, "neg")).unwrap();
    let report = verify(&mut g, |_, _, _| Attempt::EngineError);
    let id = "n5/termination_step";
    for n in [typed_scan(true, "neg"), typed_scan(false, "square")] {
        let next = reverify(&g, &n).unwrap();
        assert_eq!(next.status(id), Some(&State::Unverified));
    }
    assert_eq!(report[id], Schedule::NoRoute);
    assert!(g.checks.keys().all(|id| g.binding(id).is_none()));
}

#[test]
fn unbound_control_rejects_negative_delivery() {
    let prior = typed_scan(false, "neg");
    let mut db = Contracts::default();
    let mut c = Contract::standard(false);
    c.clauses.insert(Clause::Gradient("out".into()));
    let key = db.put_contract(c).unwrap();
    db.attach(prior.children()[0].children()[0].subject(), key)
        .unwrap();
    let mut g = obligations(&prior, &db, Preset::Balanced).unwrap();
    // Same local claim names in a bound tree. Neither receipt may
    // cross into a typed occurrence with an unknown enclosing context.
    let source_node = Node::new(
        "n5",
        Kind::Scan {
            steps: 2,
            width: 1,
            start: 0,
        },
        1,
        1,
        vec![Node::new("n1", Kind::Token, 1, 1, vec![])],
    );
    let mut source_db = Contracts::default();
    let mut contract = Contract::standard(false);
    contract.clauses.insert(Clause::Gradient("out".into()));
    let key = source_db.put_contract(contract).unwrap();
    source_db
        .attach(source_node.children()[0].subject(), key)
        .unwrap();
    let source = obligations(&source_node, &source_db, Preset::Balanced).unwrap();
    for id in ["n5/termination_step", "n1.out/gradient"] {
        assert!(g.checks.contains_key(id));
        let receipt = Receipt::test(&source, id, State::Disproven, Evidence::Counterexample);
        assert!(g.record(id, receipt).is_err());
        assert!(g.binding(id).is_none());
        assert_eq!(g.status(id), Some(&State::Unverified));
    }
}
