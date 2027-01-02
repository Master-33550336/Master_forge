use super::*;
mod slots;
use mf_air::{AirBuilder, Control, Dim, InfoFlow, Kind as AirKind, Reader, Row, Type, inspection};
pub use slots::{Reconciliation, SlotStatus, reconcile};

/// Source of the ordered use walk. Keep the stored graph intact so that
/// sharing, repeated uses and the lexical boundaries survive projection.
pub struct RetainedSites {
    id: ObjectId,
    reader: Reader,
    digest: SemDigest,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkPosition {
    Child(usize),
    Operand(usize),
    Exit(usize),
}

/// Reopen a segment under its producing lock, before pruning or lowering.
pub fn retained_sites(
    bytes: &[u8],
    id: ObjectId,
    lock: &[inspection::Entry],
    limits: inspection::Limits,
) -> Result<RetainedSites, mf_air::Error> {
    let reader = inspection::decode(bytes, id, lock, limits)?;
    let digest = inspection::digest(&reader)?;
    Ok(RetainedSites { id, reader, digest })
}

impl RetainedSites {
    pub fn digest(&self) -> SemDigest {
        self.digest
    }
    pub fn reader(&self) -> &Reader {
        &self.reader
    }

    /// (consumer row, use position, producer row) in stored order.
    pub fn uses(&self) -> impl Iterator<Item = (usize, LinkPosition, usize)> + '_ {
        self.reader.views().enumerate().flat_map(|(row, view)| {
            let exit = matches!(view.kind, AirKind::Region(_));
            view.children
                .iter()
                .enumerate()
                .map(move |(i, &source)| (row, LinkPosition::Child(i), source))
                .chain(view.operands.iter().enumerate().map(move |(i, &source)| {
                    let position = if exit {
                        LinkPosition::Exit(i)
                    } else {
                        LinkPosition::Operand(i)
                    };
                    (row, position, source)
                }))
        })
    }
}

fn width(t: &Type) -> Option<u32> {
    match t {
        Type::Tensor(_, dims) => match dims.as_slice() {
            [] => Some(1),
            [Dim::Lit(w)] if *w != u32::MAX => Some(*w),
            _ => None,
        },
        _ => None,
    }
}

impl Node {
    // A typed question may still have no applicable width checker.
    pub(super) fn withheld(&self) -> Option<&'static str> {
        let row = self.site.as_ref()?;
        if self.air.is_none() {
            return Some("UnsupportedProfile");
        }
        if let AirKind::Region(params) = &row.kind
            && (params.len() > 1 || row.links.len() != 1)
        {
            return Some("AmbiguousPort");
        }
        if self.input == 0 || self.output == 0 {
            return Some("UnsupportedWidth");
        }
        if matches!(
            self.kind,
            Kind::While | Kind::Primitive | Kind::Unknown | Kind::Scan { .. } | Kind::Cond
        ) {
            return Some("CheckerUnavailable");
        }
        None
    }
}

/// Validate the whole typed snapshot before interpreting any projection.
/// The AIR walk counts only child regions against MAX_REGION_DEPTH.
/// Operand paths are iterated once per site and once per ordered use.
pub fn from_air(reader: &Reader) -> Result<Node, mf_air::Error> {
    // The checked traversal keeps the reader indices when it skips a site.
    // JOIN: use the pinned profile's verified site identities for /3.
    let sites = inspection::ordered_sites(reader)?;
    let mut b = AirBuilder::new();
    for v in reader.views() {
        b.push(Row {
            kind: v.kind.clone(),
            regions: v.children.len(),
            links: v.children.iter().chain(v.operands).copied().collect(),
            derivative: v.derivative.map(|d| *d.as_bytes()),
        });
    }
    let mut nodes = Vec::<Node>::with_capacity(b.rows().len());
    for (id, row) in b.rows().iter().enumerate() {
        let digest = sites.get(&id).copied();
        let mut parts: Vec<_> = row.links.iter().map(|&i| nodes[i].clone()).collect();
        let mut derivative = None;
        let (kind, input, output) = match &row.kind {
            AirKind::Region(params) => {
                let input = match params.as_slice() {
                    [] => parts.first().map_or(0, |n| n.input),
                    [p] => width(p).unwrap_or(0),
                    _ => 0,
                };
                let output = match parts.as_slice() {
                    [y] => y.output,
                    _ => 0,
                };
                (Kind::Region, input, output)
            }
            AirKind::Op(op) => {
                derivative = row.derivative.map(|d| op.def.derivative_meaning(d));
                let output = width(&op.ty).unwrap_or(0);
                let args = &parts[row.regions..];
                let input = args.first().map_or(output, |arg| arg.output);
                match op.def.name.as_str() {
                    _ if op.external => (Kind::Unknown, input, output),
                    "cond" => (Kind::Cond, parts[0].input, output),
                    "while" => (Kind::While, input, output),
                    "scan" => {
                        let steps = match &op.control {
                            Some(Control::Scan {
                                steps: Dim::Lit(n), ..
                            }) => *n,
                            None => {
                                let count = b.rows()[row.links[0]].links.len();
                                match &b.rows()[row.links[1 + count]].kind {
                                    AirKind::Op(x) => width(&x.ty).unwrap_or(0),
                                    _ => return Err(mf_air::Error::Binding),
                                }
                            }
                            _ => 0,
                        };
                        (
                            Kind::Scan {
                                steps,
                                width: input,
                                start: 0,
                            },
                            input,
                            output,
                        )
                    }
                    "call" if args.len() == 1 && digest.is_some() => {
                        let input = args[0].input;
                        let body = parts.remove(0);
                        let mut call = Node::new(
                            &format!("call{id}"),
                            Kind::Call { partial: false },
                            body.input,
                            output,
                            vec![body],
                        );
                        call.air = digest;
                        call.synthetic = true;
                        parts.push(call);
                        (Kind::Compose, input, output)
                    }
                    "call" => (Kind::Call { partial: true }, input, output),
                    _ if op.info_flow() == InfoFlow::Tokenwise => (Kind::Token, input, output),
                    _ => (Kind::Primitive, input, output),
                }
            }
        };
        let mut n = Node::new(&format!("n{id}"), kind, input, output, parts);
        n.air = digest;
        n.site = Some(Arc::new(row.clone()));
        n.derivative = derivative;
        nodes.push(n);
    }
    nodes.pop().ok_or(mf_air::Error::Binding)
}

#[cfg(test)]
mod tests {
    use super::*;
    use mf_air::{Arena, Op};
    fn read(b: &AirBuilder, root: usize) -> Node {
        let mut arena = Arena::default();
        let root = arena.intern(b, root).unwrap();
        from_air(&arena.read(root).unwrap()).unwrap()
    }
    fn vector(w: u32) -> Type {
        Type::f32([Dim::Lit(w)])
    }
    fn neg(d: u8, value: u32) -> Node {
        let mut b = AirBuilder::new();
        let x = b.op(Op::builtin("const", vector(4), value), &[]);
        let y = b.op(Op::builtin("neg", vector(4), 0), &[x]);
        b.bind(y, [d; 32]).unwrap();
        let root = b.region(&[], &[y]);
        read(&b, root)
    }
    fn contracts(n: &Node) -> Contracts {
        let mut db = Contracts::default();
        let mut work = vec![n];
        while let Some(node) = work.pop() {
            let mut c = Contract::standard(false);
            if node.id == "n1" || node.id == "n2" {
                c.clauses.insert(Clause::Gradient("out".into()));
            }
            if db.applicability(&node.subject()).is_none() {
                let key = db.put_contract(c).unwrap();
                db.attach(node.subject(), key).unwrap();
            }
            work.extend(&node.children);
        }
        db
    }
    #[test]
    fn region_and_call_use_declared_parameter() {
        let mut b = AirBuilder::new();
        let x = b.op(Op::builtin("const", vector(4), 0), &[]);
        let r = b.region(&[vector(5)], &[x]);
        let n = read(&b, r);
        assert_eq!((n.input, n.output), (5, 4));
        for width in [4, 5] {
            let mut db = contracts(&n);
            let mut c = Contract::standard(false);
            c.domain = (width, width);
            c.supersedes = db.applicability(&n.subject());
            let key = db.put_contract(c).unwrap();
            db.attach(n.subject(), key).unwrap();
            let mut g = obligations(&n, &db, Preset::Balanced).unwrap();
            let r = Receipt::test(&g, "n1/shape", State::Proven, Evidence::Replay);
            assert_eq!(g.record("n1/shape", r).is_ok(), width == 5);
        }
        let a = b.op(Op::builtin("input", vector(5), 0), &[]);
        let y = b.apply(Op::builtin("call", vector(4), 0), &[r], &[a]);
        let call = read(&b, y);
        assert_eq!((call.input, call.output), (5, 4));
        assert_eq!(
            generate(&call).unwrap().checks["n3/edge_width"].edge,
            Some((5, 5))
        );
        assert!(matches!(call.children[1].subject(), Subject::Local(_)));
    }
    #[test]
    fn refuse_lossy_widths() {
        for dims in [
            [Dim::Lit(4), Dim::Lit(5)],
            [Dim::Var("T".into()), Dim::Lit(4)],
        ] {
            let mut b = AirBuilder::new();
            let ty = Type::f32(dims);
            let x = b.op(Op::builtin("input", ty.clone(), 0), &[]);
            let y = b.op(Op::builtin("neg", ty, 0), &[x]);
            let n = read(&b, y);
            // §53.12, line 6538, narrowing 21. Do not turn a matrix
            // into a vector or lose the primitive's own questions.
            let g = generate(&n).unwrap();
            for id in ["n0/shape", "n1/shape"] {
                let check = &g.checks[id];
                assert_eq!(check.diagnostic(), Some("UnsupportedWidth"));
                assert_eq!(check.route(), Route::Unresolved);
                assert!(!check.premises);
            }
            assert_eq!(n.children()[0].id(), "n0");
            assert!(!g.checks.keys().any(|k| k.ends_with("/ContractMissing")));
        }
    }
    #[test]
    fn one_attachment_per_air_site() {
        let n = neg(1, 0);
        let mut db = Contracts::default();
        let mut c = Contract::standard(false);
        c.clauses.insert(Clause::Gradient("out".into()));
        let id = db.put_contract(c).unwrap();
        db.attach(n.children[0].subject(), id).unwrap();
        let g = obligations(&n, &db, Preset::Balanced).unwrap();
        assert!(g.checks.contains_key("n1.out/gradient"));
        assert!(!g.checks.contains_key("op1.out/gradient"));
    }
    #[test]
    fn derivative_edit_preserves_only_primal_claims() {
        let n = neg(1, 0);
        let db = contracts(&n);
        let mut g = obligations(&n, &db, Preset::Frontier).unwrap();
        let kernel = Evidence::Kernel {
            g1_to_g4: true,
            six_kernels: true,
            workload: false,
            numerical: false,
        };
        for id in ["n1.out/gradient", "n2.out/gradient", "n2/shape"] {
            g.record(id, Receipt::test(&g, id, State::Proven, kernel))
                .unwrap();
        }
        let same = reverify(&g, &neg(1, 0)).unwrap();
        let changed = reverify(&g, &neg(2, 0)).unwrap();
        for id in ["n1.out/gradient", "n2.out/gradient"] {
            assert_eq!(same.status(id), Some(&State::Proven));
            assert_eq!(changed.status(id), Some(&State::Unverified));
        }
        assert_eq!(changed.status("n2/shape"), Some(&State::Proven));
        assert_ne!(changed.key("n2/sign_off"), g.key("n2/sign_off"));
    }
    #[test]
    fn air_rewrites_require_a_new_design() {
        let n = neg(1, 0);
        assert!(n.clone().with_rewrites(vec![Rewrite::Insert]).is_err());
        assert!(n.with_rewrites(vec![Rewrite::Insert]).is_err());
        let local = Node::new("x", Kind::Token, 4, 4, vec![]);
        assert!(local.with_rewrites(vec![Rewrite::Insert]).is_ok());
    }
    #[test]
    fn changed_air_content_changes_keys_with_equal_local_widths() {
        let a = generate(&neg(1, 0)).unwrap();
        let b = generate(&neg(1, 1)).unwrap();
        assert_ne!(a.key("n0/shape"), b.key("n0/shape"));
        assert_ne!(a.key("n2/shape"), b.key("n2/shape"));
    }
}

#[cfg(test)]
mod attention;
#[cfg(test)]
mod census;
#[cfg(test)]
mod reader_tests;
#[cfg(test)]
mod slot_tests;
