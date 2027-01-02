//! Trusted side of a prediction call. Only Predict or Loss leaves this
//! boundary. The predictor never supplies the permission or the readback.
use mf_types::records::{
    InputSlice, NonEmpty, Predict, PredictInput, PredictionMode, PredictionPlan, Visit,
};

/// Fields known before the executable returns its prediction and next states.
#[derive(Clone, PartialEq)]
pub struct Binding {
    pub trajectory: [u8; 32],
    pub attempt: u64,
    pub epoch: u64,
    pub generation: u64,
    pub visit: Visit,
    pub lane: u64,
    pub inputs: NonEmpty<InputSlice>,
    pub predecessor: [u8; 32],
    pub targets: [u8; 32],
    pub states: usize,
}

/// Derived independently from the objective, verified order and representation.
/// The values include only the current lane's checked state and allowed views.
#[derive(Clone, PartialEq)]
pub struct Permission {
    pub plan: PredictionPlan,
    pub binding: Binding,
    pub values: Predict,
}

/// Effective loads of the selected executable path, including discarded
/// lanes and next-state production. Unresolved accesses cannot be spans.
pub enum Read {
    Span(InputSlice),
    ExtraView,
    SharedPage,
    GeneratorKey,
    FreeIndex,
    UnknownBounds,
    FutureTransform,
    Alias,
    Query,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
    Authority,
    Binding,
    Bounds,
    Proof,
    Copy,
    Capture,
    Target,
}

/// JOIN: the approved execution route supplies independent readback, fresh
/// isolation and the live fence. No counted work or protected claim here.
pub trait Authority {
    fn current(&mut self, permission: &Permission) -> bool;
    fn parallel_proven(&mut self, permission: &Permission) -> bool;
    fn refused(&mut self, why: Reason);
}

/// All public failures look alike, including a guess outside the last row.
#[derive(Debug, PartialEq, Eq)]
pub struct Refused;
impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Read refused. Check the approved view and the current call.")
    }
}

pub struct Reader {
    pub limit: usize,
    pub depth: usize,
}

impl Permission {
    fn valid(&self) -> bool {
        let slices = &self.binding.inputs.0;
        !slices.is_empty()
            && slices.iter().all(|s| s.start < s.end)
            && matches!(
                (&self.plan.mode, &self.values.input),
                (PredictionMode::S, PredictInput::S(_))
                    | (PredictionMode::WScan, PredictInput::WScan(_))
                    | (PredictionMode::WParallel, PredictInput::WParallel(_))
                    | (PredictionMode::O(_), PredictInput::O(_))
            )
    }

    fn allows(&self, read: &Read) -> bool {
        let Read::Span(actual) = read else {
            return false;
        };
        self.binding.inputs.0.iter().any(|span| {
            actual.manifest == span.manifest
                && actual.record == span.record
                && span.start <= actual.start
                && actual.start < actual.end
                && actual.end <= span.end
        })
    }
}

impl Reader {
    pub fn predict(
        &self,
        authority: &mut impl Authority,
        permission: &Permission,
        readback: &Permission,
        loads: &[Read],
    ) -> Result<Predict, Refused> {
        self.check_prediction(authority, permission, readback, loads)
            .map_err(|why| {
                authority.refused(why);
                Refused
            })
    }

    fn check_prediction(
        &self,
        authority: &mut impl Authority,
        permission: &Permission,
        readback: &Permission,
        loads: &[Read],
    ) -> Result<Predict, Reason> {
        if !authority.current(permission) {
            return Err(Reason::Authority);
        }
        if !permission.valid() || permission != readback {
            return Err(Reason::Binding);
        }
        if loads.is_empty() || !loads.iter().all(|read| permission.allows(read)) {
            return Err(Reason::Bounds);
        }
        if permission.plan.mode == PredictionMode::WParallel
            && !authority.parallel_proven(permission)
        {
            return Err(Reason::Proof);
        }
        // Round trip the fixed typed surface into independent bounded storage.
        let bytes = permission
            .values
            .encode(self.limit, self.depth)
            .map_err(|_| Reason::Copy)?;
        let input = Predict::decode(&bytes, self.limit, self.depth).map_err(|_| Reason::Copy)?;
        if !authority.current(permission) {
            return Err(Reason::Authority);
        }
        Ok(input)
    }
}

#[cfg(test)]
mod tests;

mod release;
pub use release::Commitments;
