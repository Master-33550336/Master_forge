//! Per-request compilation. No component may supply its own readback verdict.
use super::{
    Facts, RecordLimits, analyse, current_support,
    search::{Block, Gate, Limits, Pathway, Space},
};
use mf_air::se3::{self, Digest};
use mf_types::{
    ObjectType, Reason,
    records::{
        Compilation, CompilePlan, CompileRequest, CompileResult, CompiledArtifact, Fallback,
        NonEmpty, NotLowerable, PlanFailure, Program, QueryRegion, QueryScope, RegionChoice,
        RegionSupport, SearchStop,
    },
};
use std::collections::BTreeSet;

/// Trusted, request-scoped services. Each method checks the original
/// bindings under the producing lock. Fail closed on an absent dependency.
/// The inventory is pinned for this search, never for subsequent issue.
pub trait CompileChecks {
    /// Node, connected region, transfer, fork, reset and joint placement
    /// checks, including reservations, certificates and external budgets.
    fn gate(&mut self, gate: Gate, choices: &[Option<usize>]) -> Result<(), Block>;
    /// The exact registered choice at this submitted domain position.
    fn region(&self, region: usize, choice: usize) -> &RegionChoice;
    /// Generate the candidate and resolve arithmetic, placement and maps.
    fn lower(
        &mut self,
        request: &CompileRequest,
        choices: &[Option<usize>],
    ) -> Result<(CompilePlan, Program), Block>;
    /// Reopen the response and its evidence. Return the independent live
    /// inventory epoch and driver for this device alongside the response.
    fn support(&self, id: Digest, device: Digest) -> Result<(&RegionSupport, u64, Digest), Block>;
    /// JOIN: independent package and program checks, policy and obligations.
    /// A missing proof excludes this variant. Exhaustion returns Budget.
    fn readback(
        &mut self,
        request: &CompileRequest,
        plan: &CompilePlan,
        program: &Program,
    ) -> Result<CompiledArtifact, Block>;
    /// Require independent placement, schedule, readback and policy for
    /// the precommitted alternative before accepting the original.
    fn fallback(&mut self, plan: &CompilePlan, fallback: &Fallback) -> Result<(), Block>;
}

fn blob(bytes: &[u8]) -> Digest {
    *ObjectType::BLOB.id_of(bytes).as_bytes()
}

fn encoding(e: Reason) -> Block {
    match e {
        Reason::Size | Reason::Depth | Reason::Quota => Block::Budget,
        _ => Block::Excluded("Reopen a well-formed canonical record."),
    }
}

fn check_support(
    checks: &impl CompileChecks,
    q: &QueryRegion,
    id: Digest,
    device: Digest,
    limits: RecordLimits,
) -> Result<(), Block> {
    let (answer, epoch, driver) = checks.support(id, device)?;
    let query = blob(&q.encode(limits.bytes, limits.depth).map_err(encoding)?);
    if !current_support(answer, query, epoch, device, driver)
        || blob(
            &answer
                .encode(limits.bytes, limits.depth)
                .map_err(encoding)?,
        ) != id
        || q.memory
            .iter()
            .any(|m| m.required_bytes > m.available_bytes)
    {
        return Err(Block::Excluded(
            "Check current support and capacity for the exact query.",
        ));
    }
    Ok(())
}

struct Request<'a> {
    input: &'a CompileRequest,
    id: Digest,
    limits: RecordLimits,
    space: &'a Space<'a>,
}

impl Request<'_> {
    fn region(&self, checks: &impl CompileChecks, r: usize, i: usize) -> Result<(), Block> {
        let choice = checks.region(r, i);
        if choice.query.scope != QueryScope::Region(choice.region) {
            return Err(Block::Excluded("Match the connected query to its region."));
        }
        if let Pathway::Primary(rank) = self.space.domains[r][i].path
            && self.input.pathway_preference.get(rank) != Some(&choice.pathway)
        {
            return Err(Block::Excluded(
                "Bind the requested pathway in preference order.",
            ));
        }
        check_support(
            checks,
            &choice.query,
            choice.support,
            choice.device,
            self.limits,
        )
    }

    fn assemble(
        &self,
        checks: &impl CompileChecks,
        indices: &[usize],
        plan: &CompilePlan,
        p: &Program,
    ) -> Result<(), Block> {
        let RecordLimits { bytes, depth } = self.limits;
        plan.encode(bytes, depth).map_err(encoding)?;
        if plan.request != self.id
            || plan.variant != p.maps.variant
            || !p.maps.source_closure.0.contains(&self.input.root.root)
            || plan.selection_rule != p.arithmetic.selection_rule
            || p.placement.target != self.input.target
            || plan.program.schedule_id != p.schedule_id
            || plan.program.program_id != p.program_id(bytes, depth).map_err(encoding)?
            || plan.transfers != p.placement.transfers
            || plan.fences != p.placement.fences
        {
            return Err(Block::Excluded(
                "Resolve this request, variant, placement and both program identities together.",
            ));
        }
        let QueryScope::WholePlan(whole) = &plan.whole_plan.scope else {
            return Err(Block::Excluded("Supply the whole placement query."));
        };
        let mut regions = BTreeSet::new();
        if plan.regions.0.len() != indices.len()
            || plan
                .regions
                .0
                .iter()
                .enumerate()
                .any(|(r, c)| c != checks.region(r, indices[r]) || !regions.insert(c.region))
            || whole
                .regions
                .0
                .iter()
                .copied()
                .ne(plan.regions.0.iter().map(|c| c.region))
            || plan.whole_plan.allowed_fallbacks != plan.fallbacks
            || plan.whole_plan.memory != plan.capacity
            || plan.regions.0.iter().any(|r| {
                r.query
                    .allowed_fallbacks
                    .0
                    .iter()
                    .any(|f| !plan.fallbacks.0.contains(f))
            })
        {
            return Err(Block::Excluded(
                "Cover every selected region, capacity and fallback in the assembled query.",
            ));
        }
        check_support(
            checks,
            &plan.whole_plan,
            plan.support,
            self.input.target,
            self.limits,
        )
    }
}

fn failure(reason: String) -> PlanFailure {
    PlanFailure {
        role: None,
        edge: None,
        operation: None,
        shape: None,
        reason,
    }
}

/// Compile against a finite registered space and the budgets resolved for
/// this request. Retain only a fully checked incumbent and the failures.
/// Input binding errors are separate from search and program outcomes.
pub fn compile(
    design: &se3::Program,
    request: &CompileRequest,
    space: &Space<'_>,
    limits: Limits,
    records: RecordLimits,
    checks: &mut impl CompileChecks,
) -> Result<(CompileResult, Option<CompilePlan>), Reason> {
    let RecordLimits { bytes, depth } = records;
    let facts = analyse::<Facts>(design).map_err(|_| Reason::Malformed)?;
    if request.root.profile != se3::PROFILE
        || request.root.schema != *se3::schema()
        || request.root.root != facts.root
    {
        return Err(Reason::Digest);
    }
    let ctx = Request {
        input: request,
        id: blob(&request.encode(bytes, depth)?),
        limits: records,
        space,
    };
    let mut pending = None;
    let mut checked = None;
    let mut best: Option<(Vec<usize>, CompilePlan, CompiledArtifact)> = None;
    let report = space.search(limits, |gate, choices| match gate {
        Gate::Region(r) => {
            let i = choices[r].ok_or(Block::Excluded("Choose a region candidate."))?;
            ctx.region(checks, r, i)?;
            checks.gate(gate, choices)
        }
        Gate::Whole => {
            let indices: Vec<_> = choices.iter().copied().flatten().collect();
            let (plan, p) = checks.lower(request, choices)?;
            ctx.assemble(checks, &indices, &plan, &p)?;
            checks.gate(gate, choices)?;
            pending = Some((indices, plan, p));
            Ok(())
        }
        Gate::Program => {
            let (indices, plan, p) = pending
                .take()
                .ok_or(Block::Excluded("Resolve the whole plan first."))?;
            let artifact = checks.readback(request, &plan, &p)?;
            if artifact.schedule_id != plan.program.schedule_id
                || artifact.program_id != plan.program.program_id
                || artifact.device != request.target
            {
                return Err(Block::Excluded(
                    "Bind the checked artifact to this program and device.",
                ));
            }
            checked = Some((indices, plan, artifact));
            Ok(())
        }
        Gate::Fallbacks => {
            let (indices, plan, artifact) = checked
                .take()
                .ok_or(Block::Excluded("Check the program first."))?;
            for f in &plan.fallbacks.0 {
                checks.fallback(&plan, f)?;
            }
            if best
                .as_ref()
                .is_none_or(|(old, ..)| space.better(&indices, old))
            {
                best = Some((indices, plan, artifact));
            }
            Ok(())
        }
        _ => checks.gate(gate, choices),
    });
    let mut failures = Vec::new();
    for refusal in report.refused {
        let why = match &refusal.cause {
            Block::Unsupported(name) => name.as_str(),
            Block::Budget => "Budget exhausted.",
            Block::Excluded(s) => s,
        };
        failures.push(failure(format!(
            "{:?} for {:?}. {why}",
            refusal.gate, refusal.choices
        )));
    }
    let (result, plan) = if let Some((indices, mut plan, artifact)) = best {
        if report.chosen != Some(indices) {
            return Err(Reason::Malformed);
        }
        plan.refused.extend(failures);
        if report.unfinished {
            plan.refused
                .push(failure("Budget exhausted. Search unfinished.".into()));
        }
        plan.encode(bytes, depth)?;
        (Compilation::Compiled(Box::new(artifact)), Some(plan))
    } else if report.unfinished {
        (
            Compilation::Inconclusive(Box::new(SearchStop::Budget(failures))),
            None,
        )
    } else {
        let pathway = request
            .pathway_preference
            .first()
            .cloned()
            .unwrap_or_default();
        (
            Compilation::NotLowerable(Box::new(NotLowerable {
                pathway,
                reasons: NonEmpty(failures),
            })),
            None,
        )
    };
    let answer = CompileResult { result };
    answer.encode(bytes, depth)?;
    Ok((answer, plan))
}
