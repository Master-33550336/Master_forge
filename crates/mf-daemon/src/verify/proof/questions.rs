use super::super::{
    obligations::{Class, Evidence},
    policy::{Action, Preset, Requirement, Rule, required},
};
use super::{Budget, CheckedDesign, Point, check_coverage};
use mf_types::{
    ObjectType,
    records::{Answer, FiniteAnswer, FiniteRequest, FiniteResponse, Slot},
};

/// JOIN: the locked template mapping supplies the exact slot fields for
/// each graph position, including any whole-subject duties. It is separate
/// from the reader that supplies the independent list.
pub fn generate(
    design: &CheckedDesign<'_>,
    budget: Budget,
    mut mapping: impl FnMut(usize, &[(usize, usize)], Point) -> Result<Vec<Slot>, &'static str>,
) -> Result<FiniteRequest, &'static str> {
    let mut required = Vec::new();
    let mut remaining = budget.bytes;
    design.walk(budget, |region, path, point| {
        for slot in mapping(region, path, point)? {
            let size = slot
                .encode(remaining, budget.depth)
                .map_err(|_| "Check the slot encoding and the request budget.")?
                .len();
            remaining -= size;
            required.push(slot);
        }
        Ok(())
    })?;
    if required.is_empty() {
        return Err("No duties were generated. Check the current templates.");
    }
    let request = FiniteRequest {
        design: *design.design().as_bytes(),
        required,
    };
    request
        .encode(budget.bytes, budget.depth)
        .map_err(|_| "The request did not fit. Check the encoding budget.")?;
    Ok(request)
}

/// Run every mapped check, even after a sufficient rule failed. The
/// evaluator reports an inconclusive answer for an attempted open claim.
/// Errors in delivery or binding leave the whole batch incomplete.
pub fn check_all(
    independent: &FiniteRequest,
    generated: &FiniteRequest,
    budget: Budget,
    mut evaluate: impl FnMut(usize, &Slot) -> Result<Answer, &'static str>,
) -> Result<FiniteResponse, &'static str> {
    if independent != generated || independent.required.is_empty() {
        return Err("Resolve the disagreement in required checks before evaluating.");
    }
    if generated.required.len() > budget.work {
        return Err("The checks exceed the work budget. Revisit the reservation.");
    }
    let bytes = generated
        .encode(budget.bytes, budget.depth)
        .map_err(|_| "Check the finite request and its encoding budget.")?;
    let mut remaining = budget.bytes - bytes.len();
    let mut answers = Vec::new();
    for (index, slot) in generated.required.iter().enumerate() {
        let answer = evaluate(index, slot)?;
        super::check_answer(slot, &answer)?;
        let size = answer
            .encode(remaining, budget.depth)
            .map_err(|_| "Check the finite answer and its encoding budget.")?
            .len();
        remaining -= size;
        answers.push(FiniteAnswer {
            slot: slot.clone(),
            answer,
        });
    }
    let response = FiniteResponse {
        request: *ObjectType::BLOB.id_of(&bytes).as_bytes(),
        answers,
    };
    check_coverage(
        independent,
        generated,
        &response,
        budget.bytes,
        budget.depth,
    )?;
    Ok(response)
}

/// Tie order for methods applicable to one exact claim.
#[derive(Debug, Clone, Copy, PartialOrd, Ord, PartialEq, Eq)]
pub enum Method {
    Direct,
    Enumeration,
    Lemma,
    SolverSearch,
    Proof,
}

#[derive(Debug, Clone, Copy)]
pub struct Offer {
    pub method: Method,
    /// Strongest evidence the complete route can deliver. A solver search
    /// counts only through its separate qualifying check.
    pub result: Evidence,
    pub cost: Option<u64>,
    pub version: u64,
}

/// Plan within one claim and observation scope. The caller supplies only
/// available methods for the current placement. Selection grants no status.
/// An unpriced attempt still runs under the same hard reservation.
pub fn route(
    preset: Preset,
    action: Action,
    class: Class,
    offers: &[Offer],
    budget: u64,
) -> Option<&Offer> {
    let rule = match required(preset, action, class) {
        Requirement::Required(r) | Requirement::Optional(r) => r,
        Requirement::Absent | Requirement::Disabled => return None,
    };
    if budget == 0 || rule == Rule::Signed {
        return None;
    }
    offers
        .iter()
        .filter(|o| o.cost.is_none_or(|c| c <= budget))
        .filter(|o| match (o.method, o.result) {
            (Method::Direct, Evidence::Replay) | (Method::Enumeration, Evidence::Enumeration) => {
                rule == Rule::Structural
            }
            (
                Method::Direct,
                Evidence::Eve {
                    workload: true,
                    numerical,
                },
            ) => rule == Rule::Workload && (class != Class::Numerical || numerical),
            (
                Method::Lemma | Method::Proof | Method::SolverSearch,
                Evidence::Kernel {
                    g1_to_g4: true,
                    six_kernels,
                    workload,
                    numerical,
                },
            ) => {
                (preset != Preset::Strict || six_kernels)
                    && (rule != Rule::Workload || workload)
                    && (class != Class::Numerical || numerical)
            }
            _ => false,
        })
        .min_by_key(|o| (o.cost.is_none(), o.cost, o.method, o.version))
}
