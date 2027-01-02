//! Logical rounds before placement. Only adjacent independent literal
//! materializations may share a round. Every other row joins the previous
//! round before its guards, faults, child visits or writes.
use super::{Analysis, Facts, analysis::with_checked, schedule::source::Source, search::Block};
use mf_air::se3::{self, Input, Node, Region};
use mf_air::v3_types::{Dim, Fault, Role, Type};
use std::ops::Range;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OrderMode {
    Serial,
    Parallel,
    Retry,
}

#[derive(Clone, Copy, Debug)]
pub enum Selector {
    Condition(bool),
    Index(i128),
}

/// These are instructions for a later lowering, never evidence of delivery.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommitPlan {
    /// After every reader and check, publish one complete state product.
    JoinThenCommit,
    /// Preserve the original occurrence and resolve it before any issue.
    Reconcile,
}

#[derive(Debug)]
pub enum OrderError {
    Invalid(se3::Error),
    Selector,
    Fault(Fault),
    Incomplete,
}

impl std::fmt::Display for OrderError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Invalid(e) => e.fmt(f),
            Self::Selector => {
                f.write_str("Check the control site and supply its declared selector.")
            }
            Self::Fault(fault) => write!(
                f,
                "Stop at the source fault {fault:?} before entering a child."
            ),
            Self::Incomplete => {
                f.write_str("Keep the old state. Supply every declared next value in order.")
            }
        }
    }
}
impl std::error::Error for OrderError {}

pub struct OrderedRegion<'a> {
    source: &'a Region,
    rounds: Vec<Range<usize>>,
}

impl<'a> OrderedRegion<'a> {
    pub fn source(&self) -> &'a Region {
        self.source
    }

    /// Row ranges, each with a barrier before the following range. The
    /// position within a range is the deterministic linearization.
    pub fn rounds(&self) -> &[Range<usize>] {
        &self.rounds
    }

    /// Check the whole yield map, including passthroughs and explicit carry
    /// ports. Compare result numbers as well as producers.
    pub fn check_exit(&self, draft: &[Input]) -> Result<(), OrderError> {
        let expected = &self.source.yields;
        if draft.len() != expected.len()
            || draft.iter().zip(expected).any(|(a, (_, b))| match (a, b) {
                (Input::Parameter(i), Input::Parameter(j)) => i != j,
                (Input::Result(i, p), Input::Result(j, q)) => i != j || p != q,
                _ => true,
            })
        {
            return Err(OrderError::Incomplete);
        }
        Ok(())
    }
}

pub struct Order<'a> {
    pub(super) source: Result<Source, Block>,
    pub(super) facts: Facts<'a>,
    mode: OrderMode,
    regions: Vec<OrderedRegion<'a>>,
}

impl<'a> Order<'a> {
    pub fn root(&self) -> se3::Digest {
        self.facts.root
    }

    pub fn entry(&self) -> &OrderedRegion<'a> {
        self.regions.last().expect("checked program has an entry")
    }

    pub fn regions(&self) -> &[OrderedRegion<'a>] {
        &self.regions
    }

    /// The parent holds a single conditional instruction. Both bodies are
    /// checked for admission. Only one is visited, even after interruption.
    pub fn arm(
        &self,
        parent: usize,
        row: usize,
        selector: Selector,
    ) -> Result<&OrderedRegion<'a>, OrderError> {
        let node = self
            .regions
            .get(parent)
            .and_then(|region| region.source.rows.get(row))
            .ok_or(OrderError::Selector)?;
        let index = match (node.operation.as_str(), selector) {
            ("core.ctrl/cond@1", Selector::Condition(test)) => usize::from(!test),
            ("core.ctrl/switch@1", Selector::Index(i)) => {
                usize::try_from(i).map_err(|_| OrderError::Fault(Fault::SwitchIndexOutside))?
            }
            _ => return Err(OrderError::Selector),
        };
        let child = node
            .children
            .get(index)
            .ok_or(OrderError::Fault(Fault::SwitchIndexOutside))?;
        Ok(&self.regions[*child])
    }

    /// Retry needs dispatcher reconciliation of DeliveryRecovery. A child
    /// produces private draft values only. The root owns the sole commit.
    pub fn commit_plan(&self, draft: &[Input]) -> Result<CommitPlan, OrderError> {
        self.entry().check_exit(draft)?;
        Ok(match self.mode {
            OrderMode::Retry => CommitPlan::Reconcile,
            OrderMode::Serial | OrderMode::Parallel => CommitPlan::JoinThenCommit,
        })
    }
}

fn independent(node: &Node) -> bool {
    node.operation == "core.tensor/const@1"
        && node.attributes.instance.is_none()
        && node.inputs.is_empty()
        && node.children.is_empty()
        && matches!(node.results.as_slice(), [p] if p.role == Role::Value &&
            matches!(&p.ty,Type::Tensor(_, axes) if axes.iter().all(|a| matches!(a.dim,Dim::Literal(_)))))
}

/// Preserve submitted order including operations with no data consumers.
/// A parallel group needs disjoint physical destinations at placement too.
pub fn plan_order(design: &se3::Program, mode: OrderMode) -> Result<Order<'_>, OrderError> {
    let (facts, source) = with_checked(design, |input, bytes, exchange| {
        (Facts::run(input), Source::project(design, bytes, exchange))
    })
    .map_err(OrderError::Invalid)?;
    let regions = design
        .regions
        .iter()
        .map(|source| {
            let mut rounds = Vec::new();
            let mut start = 0;
            while start < source.rows.len() {
                let mut end = start + 1;
                if mode == OrderMode::Parallel && independent(&source.rows[start]) {
                    while end < source.rows.len() && independent(&source.rows[end]) {
                        end += 1;
                    }
                }
                rounds.push(start..end);
                start = end;
            }
            OrderedRegion { source, rounds }
        })
        .collect();
    Ok(Order {
        source,
        facts,
        mode,
        regions,
    })
}
