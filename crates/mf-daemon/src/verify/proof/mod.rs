//! Finite structural checks and verification questions.
//! A complete answer list is separate from both the results and their admission.

use mf_types::{
    ObjectType,
    records::{Answer, FiniteRequest, FiniteResponse, Slot},
};

#[cfg(test)]
mod comparison_tests;

/// Check the independent count, generated duties and actual answers, preserving
/// all uses of the same claim. This verifies correspondence only, including
/// for attempts that did not finish. It does not certify any answer.
pub fn check_coverage(
    independent: &FiniteRequest,
    generated: &FiniteRequest,
    response: &FiniteResponse,
    bytes: usize,
    depth: usize,
) -> Result<(), &'static str> {
    if independent.required.is_empty() {
        return Err("No structural checks were supplied. Rebuild the required list.");
    }
    if independent != generated {
        return Err("The two lists disagree. Compare every site, port and claim in order.");
    }
    let encoded = generated
        .encode(bytes, depth)
        .map_err(|_| "Check the finite request and its encoding budget.")?;
    if ObjectType::BLOB.id_of(&encoded).as_bytes() != &response.request {
        return Err("The answers belong to another request. Recheck this design.");
    }
    response
        .encode(bytes - encoded.len(), depth)
        .map_err(|_| "Check the finite response and its encoding budget.")?;
    if generated.required.len() != response.answers.len() {
        return Err("The answer count differs. Supply exactly one answer per required check.");
    }
    for (slot, item) in generated.required.iter().zip(&response.answers) {
        if slot != &item.slot {
            return Err("An answer is out of place. Check its use, port and exact claim.");
        }
        check_answer(slot, &item.answer)?;
    }
    Ok(())
}

fn check_answer(slot: &Slot, answer: &Answer) -> Result<(), &'static str> {
    if answer.claim != slot.claim || answer.challenge.is_some() || answer.solution.is_some() {
        return Err("Supply the finite answer for this claim without a kernel submission.");
    }
    Ok(())
}

mod finite;
pub use finite::{Budget, CheckedDesign, Domain, Point, inspect};
#[cfg(test)]
mod finite_tests;

mod questions;
pub use questions::{Method, Offer, check_all, generate, route};
#[cfg(test)]
mod route_tests;
