//! Deterministic search over the finite component domains of one request.
//! Indices always refer to the submitted domains, including in refusals.
//! A search result cannot by itself authorize issue.
use std::collections::BTreeSet;

#[cfg(test)]
mod tests;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Family {
    Stock,
    Adapted,
    Composed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Pathway {
    /// Registered whole pathway in request order.
    Primary(usize),
    /// Policy-eligible reference or experimental pathway in request order.
    Reserve(usize),
}

#[derive(Clone, Copy, Debug)]
pub struct Variant<'a> {
    pub path: Pathway,
    pub family: Family,
    pub preference: usize,
    /// Complete canonical variant bytes, not a truncated key or a score.
    pub key: &'a [u8],
}

pub struct Space<'a> {
    pub domains: Vec<Vec<Variant<'a>>>,
    /// Directed boundaries between regions in source order.
    pub edges: Vec<(usize, usize)>,
    pub fork: bool,
    pub reset: bool,
}

#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub steps: usize,
    pub kernels: usize,
    /// Total region indices available to store failed attempts.
    pub record_slots: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gate {
    Domain,
    /// Every operation in this region, then the connected region itself.
    Node(usize),
    Region(usize),
    Edge(usize),
    Fork,
    Reset,
    /// Includes joint capacity, transfers, fences, effects and reservations.
    Whole,
    Program,
    /// Includes a separate placement and program check for every fallback.
    Fallbacks,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Block {
    Unsupported(String),
    Excluded(&'static str),
    Budget,
}

#[derive(Debug)]
pub struct Refusal {
    pub choices: Vec<Option<usize>>,
    pub gate: Gate,
    pub cause: Block,
}

#[derive(Debug, Default)]
pub struct Report {
    pub chosen: Option<Vec<usize>>,
    pub unfinished: bool,
    pub refused: Vec<Refusal>,
}

struct Stop;
type Step<T> = Result<T, Stop>;
type Checks<'a> = dyn FnMut(Gate, &[Option<usize>]) -> Option<Result<(), Block>> + 'a;

struct Run<'a> {
    left: Limits,
    choices: Vec<Option<usize>>,
    check: &'a mut Checks<'a>,
    report: Report,
}

impl Run<'_> {
    fn spend(&mut self, n: usize) -> Step<()> {
        self.left.steps = self.left.steps.checked_sub(n).ok_or(Stop)?;
        Ok(())
    }

    fn record(&mut self, gate: Gate, cause: Block) -> Step<()> {
        self.left.record_slots = self
            .left
            .record_slots
            .checked_sub(self.choices.len().max(1))
            .ok_or(Stop)?;
        self.report.unfinished |= cause == Block::Budget;
        self.report.refused.push(Refusal {
            choices: self.choices.clone(),
            gate,
            cause,
        });
        Ok(())
    }

    fn passes(&mut self, gate: Gate) -> Step<bool> {
        self.spend(1)?;
        // Do not start a check whose negative result could not be retained.
        if self.left.record_slots < self.choices.len().max(1) {
            return Err(Stop);
        }
        if let Err(reason) = (self.check)(gate, &self.choices).ok_or(Stop)? {
            self.record(gate, reason)?;
            return Ok(false);
        }
        Ok(true)
    }
}

struct Branch {
    region: usize,
    remaining: std::vec::IntoIter<usize>,
}

impl Space<'_> {
    /// Resolve
    /// each gate against the actual request, including the external lease.
    /// Budget stops never prove exclusion, even if no incumbent survives.
    pub fn search(
        &self,
        limits: Limits,
        mut check: impl FnMut(Gate, &[Option<usize>]) -> Result<(), Block>,
    ) -> Report {
        self.search_bounded(limits, |gate, choices| Some(check(gate, choices)))
    }

    /// None stops before attempting a check whose refusal would not fit.
    pub(super) fn search_bounded(
        &self,
        limits: Limits,
        mut check: impl FnMut(Gate, &[Option<usize>]) -> Option<Result<(), Block>>,
    ) -> Report {
        let mut run = Run {
            left: limits,
            choices: vec![],
            check: &mut check,
            report: Report::default(),
        };
        if self.enumerate(&mut run).is_err() {
            run.report.unfinished = true;
        }
        run.report
    }

    fn enumerate(&self, run: &mut Run<'_>) -> Step<()> {
        let n = self.domains.len();
        run.spend(n)?;
        run.spend(self.edges.len())?;
        run.choices.resize(n, None);
        if n == 0 || self.domains.iter().any(Vec::is_empty) {
            return run.record(
                Gate::Domain,
                Block::Excluded("Supply candidates for every region."),
            );
        }
        for (i, &(a, b)) in self.edges.iter().enumerate() {
            if a >= n || b >= n {
                return run.record(
                    Gate::Edge(i),
                    Block::Excluded("Bind both ends of the boundary."),
                );
            }
        }
        let mut paths = BTreeSet::new();
        let mut domains = Vec::with_capacity(n);
        for (region, offered) in self.domains.iter().enumerate() {
            run.spend(offered.len())?;
            let mut candidates: Vec<_> = (0..offered.len()).collect();
            candidates.sort_by_key(|&i| {
                let v = offered[i];
                (v.path, v.preference, v.key)
            });
            let mut eligible = Vec::new();
            for i in candidates {
                if run.left.kernels == 0 {
                    run.report.unfinished = true;
                    break;
                }
                run.left.kernels -= 1;
                run.choices[region] = Some(i);
                if run.passes(Gate::Node(region))? && run.passes(Gate::Region(region))? {
                    paths.insert(offered[i].path);
                    eligible.push(i);
                }
                run.choices[region] = None;
            }
            if eligible.is_empty() {
                return Ok(());
            }
            domains.push(eligible);
        }
        let primary = paths
            .iter()
            .copied()
            .filter(|p| matches!(p, Pathway::Primary(_)));
        let reserve = paths
            .iter()
            .copied()
            .filter(|p| matches!(p, Pathway::Reserve(_)));
        let mixed = (primary.clone().count() > 1 && n > 1).then_some(None);
        for phase in primary.map(Some).chain(mixed).chain(reserve.map(Some)) {
            self.walk(run, &domains, phase)?;
            if run.report.chosen.is_some() {
                break;
            }
        }
        if run.report.chosen.is_none() && !run.report.unfinished && run.report.refused.is_empty() {
            // All local checks passed, yet neither a whole pathway nor a
            // permitted mix spans the regions. No assembly reached a gate.
            run.record(
                Gate::Domain,
                Block::Excluded("Choose pathways that can cover every region together."),
            )?;
        }
        Ok(())
    }

    // Forward-check all remaining domains against bound neighbors. Never
    // mistake pairwise compatibility for a solution of the entire graph.
    fn branch(
        &self,
        run: &mut Run<'_>,
        domains: &[Vec<usize>],
        phase: Option<Pathway>,
    ) -> Step<Branch> {
        let mut best: Option<Branch> = None;
        for (r, domain) in domains.iter().enumerate() {
            run.spend(1)?;
            if run.choices[r].is_some() {
                continue;
            }
            let mut keep = Vec::new();
            for &i in domain {
                run.spend(1)?;
                let path = self.domains[r][i].path;
                let allowed = match phase {
                    Some(p) => path == p,
                    None => matches!(path, Pathway::Primary(_)),
                };
                if !allowed {
                    continue;
                }
                run.choices[r] = Some(i);
                let mut valid = true;
                for (edge, &(a, b)) in self.edges.iter().enumerate() {
                    run.spend(1)?;
                    if (a == r || b == r)
                        && run.choices[a].is_some()
                        && run.choices[b].is_some()
                        && !run.passes(Gate::Edge(edge))?
                    {
                        valid = false;
                        break;
                    }
                }
                run.choices[r] = None;
                if valid {
                    keep.push(i);
                }
            }
            if best.as_ref().is_none_or(|b| keep.len() < b.remaining.len()) {
                keep.sort_by_key(|&i| {
                    let v = self.domains[r][i];
                    (v.preference, v.key)
                });
                best = Some(Branch {
                    region: r,
                    remaining: keep.into_iter(),
                });
            }
        }
        best.ok_or(Stop)
    }

    // Iterative depth-first traversal. The stack holds alternatives only
    // for the current prefix, even for very long chains of regions.
    fn walk(&self, run: &mut Run<'_>, domains: &[Vec<usize>], phase: Option<Pathway>) -> Step<()> {
        let mut stack = vec![self.branch(run, domains, phase)?];
        while let Some(top) = stack.last_mut() {
            run.spend(1)?;
            let r = top.region;
            run.choices[r] = top.remaining.next();
            if run.choices[r].is_none() {
                stack.pop();
            } else if stack.len() < domains.len() {
                stack.push(self.branch(run, domains, phase)?);
            } else {
                let chosen: Vec<_> = run.choices.iter().copied().flatten().collect();
                if phase.is_none()
                    && chosen
                        .iter()
                        .enumerate()
                        .all(|(r, &i)| self.domains[r][i].path == self.domains[0][chosen[0]].path)
                {
                    continue;
                }
                if self.fork && !run.passes(Gate::Fork)?
                    || self.reset && !run.passes(Gate::Reset)?
                    || !run.passes(Gate::Whole)?
                    || !run.passes(Gate::Program)?
                    || !run.passes(Gate::Fallbacks)?
                {
                    continue;
                }
                if phase.is_some() {
                    run.report.chosen = Some(chosen);
                    return Ok(());
                }
                if run
                    .report
                    .chosen
                    .as_ref()
                    .is_none_or(|best| self.better(&chosen, best))
                {
                    run.report.chosen = Some(chosen);
                }
            }
        }
        Ok(())
    }

    pub(super) fn better(&self, left: &[usize], right: &[usize]) -> bool {
        let crossings = |x: &[usize]| {
            self.edges
                .iter()
                .filter(|&&(a, b)| self.domains[a][x[a]].path != self.domains[b][x[b]].path)
                .count()
        };
        let rank = |(r, i): (usize, usize)| {
            let v = self.domains[r][i];
            (v.preference, v.key)
        };
        crossings(left)
            .cmp(&crossings(right))
            .then_with(|| {
                left.iter()
                    .copied()
                    .enumerate()
                    .map(rank)
                    .cmp(right.iter().copied().enumerate().map(rank))
            })
            .is_lt()
    }
}
