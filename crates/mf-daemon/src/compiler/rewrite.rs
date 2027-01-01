//! Directed, single-site proposals on the entry region. Never use algebraic
//! equality as a bit-preservation proof or as a replacement decision.
use super::{Facts, analyse};
use mf_air::se3::{self, Digest, Input, Program};
use mf_air::v3_types::{DType, Element, Role, Setting, Type};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IdentityRule {
    AddPositiveZero,
    MultiplyOne,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RuleClass {
    IdealEquivalent,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum W2Class {
    Three,
}

/// Bind the requested domain and observer without treating their names as proof.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RewriteScope {
    pub domain: Digest,
    pub observations: Digest,
}

#[derive(Debug)]
pub struct RewriteProposal {
    base: Digest,
    pub candidate: Digest,
    pub site: usize,
    pub rule: IdentityRule,
    pub rule_class: RuleClass,
    pub scope: RewriteScope,
    pub class: W2Class,
    /// Checked candidate preimage for review, never a promoted artifact.
    pub exchange: Vec<u8>,
}

impl RewriteProposal {
    pub fn selected_root(&self) -> Digest {
        // JOIN: trusted classification evidence. Require binding to both roots,
        // site, rule, observer and domain before changing an artifact. Only
        // the trusted enumerator can establish exhaustive bit identity here.
        self.base
    }
}

#[derive(Debug)]
pub enum RuleError {
    Invalid(se3::Error),
    Pattern,
    Constant,
    Effect,
}

impl std::fmt::Display for RuleError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Invalid(error) => error.fmt(f),
            Self::Pattern => f.write_str(
                "Choose a used binary16 operation with the matching right-hand constant.",
            ),
            Self::Constant => {
                f.write_str("A literal word differs from the rule. Keep the original operation.")
            }
            Self::Effect => {
                f.write_str("Keep the original operation until its effects and state are checked.")
            }
        }
    }
}

impl std::error::Error for RuleError {}

/// Propose x + (+0) or x * 1 → x. Match ordered, equally typed, fixed
/// binary16 operands. A proposal neither moves a revision nor changes a plan.
/// JOIN: opening CompileRequest and the handler attach the required obligations.
pub fn apply(
    design: &Program,
    rule: IdentityRule,
    at: usize,
    scope: RewriteScope,
) -> Result<RewriteProposal, RuleError> {
    let facts = analyse::<Facts>(design).map_err(RuleError::Invalid)?;
    let entry = facts.entry();
    let row = entry.rows.get(at).ok_or(RuleError::Pattern)?.node;
    let (name, word) = match rule {
        IdentityRule::AddPositiveZero => ("core.tensor/add@1", 0u16),
        IdentityRule::MultiplyOne => ("core.tensor/mul@1", 0x3c00),
    };
    let [lhs, Input::Result(k, 0)] = row.inputs.as_slice() else {
        return Err(RuleError::Pattern);
    };
    let rhs = &entry.region.rows[*k];
    let left = match *lhs {
        Input::Parameter(i) => &entry.region.parameters[i],
        Input::Result(i, j) => &entry.region.rows[i].results[j],
    };
    if row.operation != name
        || rhs.operation != "core.tensor/const@1"
        || !matches!(&left.ty, Type::Tensor(p, _) if p.element == Element::Concrete(DType::F16))
        || left.role != Role::Value
        || row.results.as_slice() != std::slice::from_ref(left)
        || rhs.results != row.results
    {
        return Err(RuleError::Pattern);
    }
    if facts.effects.can_stop
        || facts.effects.nondeterministic
        || !entry.region.states.is_empty()
        || row.attributes.instance.is_some()
        || rhs.attributes.instance.is_some()
    {
        return Err(RuleError::Effect);
    }
    let [Some(Setting::Literal(bits))] = rhs.attributes.settings.as_slice() else {
        return Err(RuleError::Constant);
    };
    if !bits.chunks(2).all(|b| b == word.to_le_bytes()) {
        return Err(RuleError::Constant);
    }

    let mut candidate = design.clone();
    let region = candidate.regions.last_mut().ok_or(RuleError::Pattern)?;
    // Preserve other uses of the literal. Let the AIR writer remove only
    // unreachable rows and determine the new canonical numbering.
    for source in region.rows[at + 1..]
        .iter_mut()
        .flat_map(|n| &mut n.inputs)
        .chain(region.yields.iter_mut().map(|(_, v)| v))
    {
        if matches!(*source, Input::Result(i, 0) if i == at) {
            *source = *lhs;
        }
    }
    let pins = [
        se3::Pin::new(se3::PROFILE, Some(*se3::schema()), se3::Codec::Se3)
            .map_err(RuleError::Invalid)?,
    ];
    let exchange = candidate
        .encode(&pins, &Default::default())
        .map_err(RuleError::Invalid)?;
    let digest = *se3::inspect(&exchange).map_err(RuleError::Invalid)?.root();
    if digest == facts.root {
        return Err(RuleError::Pattern);
    }
    Ok(RewriteProposal {
        base: facts.root,
        candidate: digest,
        site: at,
        rule,
        rule_class: RuleClass::IdealEquivalent,
        scope,
        class: W2Class::Three,
        exchange,
    })
}
