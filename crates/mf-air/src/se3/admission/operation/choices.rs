//! Admitted elements are intersections of domains and equalities. Keep
//! independent classes separate instead of listing their Cartesian product.
use super::*;
use Element::{Concrete, Variable};

#[derive(Default, Clone)]
pub(in crate::se3::admission) struct Choices {
    parents: BTreeMap<u64, u64>,
    ranks: BTreeMap<u64, u32>,
    domains: BTreeMap<u64, Vec<DType>>,
    empty: bool,
}
impl Choices {
    fn root(&self, mut k: u64) -> u64 {
        while let Some(&next) = self.parents.get(&k) {
            k = next;
        }
        k
    }
    pub(super) fn same(&self, x: Element, y: Element) -> bool {
        x == y || matches!((x,y),(Variable(i),Variable(j)) if self.root(i)==self.root(j))
    }
    pub(super) fn restrict(&mut self, actual: Element, domain: &[DType]) {
        match actual {
            Concrete(t) => self.empty |= !domain.contains(&t),
            Variable(k) => {
                let k = self.root(k);
                let left = self.domains.entry(k).or_insert_with(|| domain.to_vec());
                left.retain(|d| domain.contains(d));
                self.empty |= left.is_empty();
            }
        }
    }
    pub(super) fn equal(&mut self, x: Element, y: Element) {
        match (x, y) {
            (Concrete(t), other) | (other, Concrete(t)) => self.restrict(other, &[t]),
            (Variable(i), Variable(j)) => {
                let (mut a, mut b) = (self.root(i), self.root(j));
                if a == b {
                    return;
                }
                let rank_a = self.ranks.get(&a).copied().unwrap_or(0);
                let rank_b = self.ranks.get(&b).copied().unwrap_or(0);
                if rank_a < rank_b {
                    std::mem::swap(&mut a, &mut b);
                }
                if rank_a == rank_b {
                    self.ranks.insert(a, rank_a + 1);
                }
                self.parents.insert(b, a);
                if let Some(domain) = self.domains.remove(&b) {
                    self.restrict(Variable(a), &domain);
                }
            }
        }
    }
    pub(super) fn equalities(&mut self, checks: &Checks) {
        for &(x, y) in &checks.element_equalities {
            self.equal(x, y);
        }
    }
    pub(super) fn inherit(&mut self, child: &Self, actual: &[Element]) -> Result<()> {
        let get = |k: u64| actual.get(k as usize).copied().ok_or_else(element);
        for (&a, &b) in &child.parents {
            self.equal(get(a)?, get(b)?)
        }
        for (&k, domain) in &child.domains {
            self.restrict(get(k)?, domain)
        }
        Ok(())
    }
    pub(in crate::se3::admission) fn check(&self) -> Result<()> {
        if self.empty { Err(element()) } else { Ok(()) }
    }
    pub(super) fn any(&self, e: Element, mut f: impl FnMut(DType) -> bool) -> bool {
        match e {
            Concrete(t) => f(t),
            Variable(k) => self
                .domains
                .get(&self.root(k))
                .map_or(decode::DTYPES, Vec::as_slice)
                .iter()
                .copied()
                .any(f),
        }
    }

    // Map body variables through signature ports (§6.3). For a table it is
    // the view's source, not the position in the emit list, that supplies E.
    pub(in crate::se3::admission) fn definition(
        &self,
        sig: &Signature,
        b: &Boundary,
        rule: &[u8],
    ) -> Result<()> {
        let invalid = || error("DefinitionInvalid", "binders");
        let elements = |p: &Port| {
            ports::precisions(&p.ty)
                .map(|p| p.element)
                .collect::<Vec<_>>()
        };
        let operand = |i: usize| match sig.operands.get(i) {
            Some(OperandRule::One(p)) => elements(p),
            _ => vec![],
        };
        let inputs: Vec<_> = if tag(rule) == 3 {
            let emit = items(field(arg(rule, 0), 1)).last().ok_or_else(invalid)?;
            items(arg(emit, 1))
                .map(|a| {
                    let k = arg(a, 0);
                    if tag(a) == 0 {
                        let i = unsigned(k) as usize;
                        if i >= sig.operands.len() {
                            vec![Concrete(DType::U32)]
                        } else {
                            operand(i)
                        }
                    } else {
                        vec![Concrete(decode::dtype(k))]
                    }
                })
                .collect()
        } else {
            (0..sig.operands.len()).map(operand).collect()
        };
        let outputs = sig
            .results
            .iter()
            .map(|r| match r {
                ResultRule::One(p) | ResultRule::Repeat(p, _) => elements(p),
                ResultRule::Group(_) => vec![],
            })
            .collect::<Vec<_>>();
        // A counted emit has one body yield. Otherwise a repeat can
        // cover many yields, all bound to the same signature port.
        let repeats = if matches!(sig.results.as_slice(), [ResultRule::Repeat(..)]) {
            b.yields.len()
        } else {
            1
        };
        let mut mapped = BTreeMap::new();
        let singleton = |e| match e {
            Variable(i) => match sig.elements[i as usize].domain.as_slice() {
                [t] => Concrete(*t),
                _ => e,
            },
            _ => e,
        };
        for (ty, formal) in b.parameters.iter().zip(&inputs).chain(
            b.yields
                .iter()
                .zip(outputs.iter().flat_map(|p| std::iter::repeat_n(p, repeats))),
        ) {
            let mut slots = formal.iter();
            for p in ports::precisions(ty) {
                let e = singleton(*slots.next().ok_or_else(invalid)?);
                match p.element {
                    Concrete(t) if e != Concrete(t) => return Err(invalid()),
                    Variable(k) => {
                        let class = self.root(k);
                        if *mapped.entry(class).or_insert(e) != e {
                            return Err(invalid());
                        }
                        if let Some(allowed) = self.domains.get(&class) {
                            let domain = match &e {
                                Concrete(t) => std::slice::from_ref(t),
                                Variable(i) => sig.elements[*i as usize].domain.as_slice(),
                            };
                            if domain.iter().any(|d| !allowed.contains(d)) {
                                return Err(invalid());
                            }
                        }
                    }
                    _ => (),
                }
            }
            if slots.next().is_some() {
                return Err(invalid());
            }
        }
        Ok(())
    }
}
