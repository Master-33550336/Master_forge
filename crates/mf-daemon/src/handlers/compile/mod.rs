//! Command handlers for compilation and plan queries.

pub use crate::compiler::compile;
use crate::compiler::{
    self, IdentityRule, RewriteProposal, RewriteScope, RuleClass, RuleError, W2Class, search::Block,
};
use crate::emission::{Lowering, ScanError, Source, Target};
use mf_air::se3::{Digest, Program};
use mf_wire::record::Obligation;

/// Resolve obligations against the whole proposal in the request's context.
/// Neither their presence nor an empty list authorizes a substitution.
pub fn apply(
    design: &Program,
    rule: IdentityRule,
    at: usize,
    scope: RewriteScope,
    obligations: impl FnOnce(&RewriteProposal) -> Result<Vec<Obligation>, RuleError>,
) -> Result<(Digest, RuleClass, W2Class, Vec<Obligation>), RuleError> {
    let proposal = compiler::apply(design, rule, at, scope)?;
    let required = obligations(&proposal)?;
    Ok((
        proposal.selected_root(),
        proposal.rule_class,
        proposal.class,
        required,
    ))
}

fn refusal(error: ScanError) -> Block {
    match error {
        ScanError::Unsupported(item) => Block::Unsupported(item),
        ScanError::Size => Block::Budget,
        ScanError::Invalid(_) => Block::Excluded("Validate the submitted program before lowering."),
    }
}

/// Generate a candidate for the named root only. The compilation gate
/// separately requires the resolved program and independent readback.
pub fn source(
    design: &Program,
    root: Digest,
    target: Target,
    limit: usize,
) -> Result<Source, Block> {
    let scan = target.supports(design).map_err(refusal)?;
    if scan.root() != root {
        return Err(Block::Excluded("Reopen the requested ordered root."));
    }
    target.emit(&scan, limit).map_err(refusal)
}

#[cfg(test)]
mod tests;
