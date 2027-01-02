//! State parts of an admitted row, in depth-first port order. The caller
//! selects the committed version for this visit, including delay and reset.
use super::{Port, VisitLengths, matches_port};
use crate::{Error::*, Number, ReferenceBudget, Result, Tensor, numbers};

#[derive(Debug)]
pub enum StatePart {
    Tensor(Tensor),
    Key([u32; 2]),
}

pub struct StateValue<'a> {
    ty: &'a Port,
    parts: Vec<StatePart>,
    has_key: bool,
    read: bool,
}

impl<'a> StateValue<'a> {
    /// Bind the actual words to a concrete state declaration. Keep tuples
    /// out of the result list and check every part against its own port.
    pub fn new(
        ty: &'a Port,
        parts: Vec<StatePart>,
        lengths: &VisitLengths,
        mut budget: ReferenceBudget,
    ) -> Result<Self> {
        budget.check()?;
        let Port::State(inner) = ty else {
            return Err(ShapeMismatch);
        };
        let mut values = parts.iter();
        let mut has_key = false;
        let mut level = std::slice::from_ref(inner.as_ref()).iter();
        let mut parents = Vec::new();
        loop {
            let Some(port) = level.next() else {
                let Some(parent) = parents.pop() else { break };
                level = parent;
                continue;
            };
            budget.check()?;
            if let Port::Tuple(children) = port {
                if parents.len() == parents.capacity() {
                    budget.reserve::<std::slice::Iter<'_, Port>>(1)?;
                    parents
                        .try_reserve_exact(1)
                        .map_err(|_| ReferenceTooLarge)?;
                }
                parents.push(level);
                level = children.iter();
                continue;
            }
            match (port, values.next()) {
                (Port::Key(s, 1), Some(StatePart::Key(_))) if s == "threefry2x32" => has_key = true,
                (Port::Tensor(..), Some(StatePart::Tensor(t))) => {
                    matches_port(port, &t.ty, lengths, false)?;
                    t.check_with_budget("state_out", Some(budget))?;
                }
                _ => return Err(ShapeMismatch),
            }
        }
        if values.next().is_some() {
            return Err(ShapeMismatch);
        }
        budget.check()?;
        Ok(Self {
            ty,
            parts,
            has_key,
            read: false,
        })
    }

    /// Only the explicit state_read row exposes these parts as values.
    pub fn state_read(&mut self) -> Result<&[StatePart]> {
        if self.has_key && self.read {
            return Err(KeyReused);
        }
        self.read = true;
        Ok(&self.parts)
    }

    /// The old version is surrendered, even when a read has used its key.
    pub fn state_out(
        self,
        next: Vec<StatePart>,
        lengths: &VisitLengths,
        budget: ReferenceBudget,
    ) -> Result<Self> {
        Self::new(self.ty, next, lengths, budget)
    }

    /// Prepare a separate step input from this reference version. The
    /// source checks its mask, active lengths and declared range on the
    /// converted words. This grants neither step credit nor a live key draw.
    pub fn step_start(
        &self,
        port: u64,
        mut budget: ReferenceBudget,
        legal: impl FnOnce(&[StatePart]) -> Result<bool>,
    ) -> Result<Vec<StatePart>> {
        budget.check()?;
        budget.reserve::<StatePart>(self.parts.len())?;
        let mut start = Vec::new();
        start
            .try_reserve_exact(self.parts.len())
            .map_err(|_| ReferenceTooLarge)?;
        for part in &self.parts {
            budget.check()?;
            start.push(match part {
                StatePart::Key(words) => StatePart::Key(*words),
                StatePart::Tensor(t) => {
                    let (element, shape) = t.ty.array()?;
                    budget.reserve::<usize>(shape.len())?;
                    let data = if numbers::floating(element) {
                        budget.reserve::<Number>(t.data.len())?;
                        // The temporary vector and its shared destination
                        // overlap only while moving this part.
                        let mut peak = budget;
                        peak.reserve::<Number>(t.data.len())?;
                        let mut words = Vec::new();
                        words
                            .try_reserve_exact(t.data.len())
                            .map_err(|_| ReferenceTooLarge)?;
                        for (i, &x) in t.data.iter().enumerate() {
                            budget.poll(i)?;
                            words.push(x.convert(element)?);
                        }
                        words.into()
                    } else {
                        t.data.clone()
                    };
                    StatePart::Tensor(Tensor {
                        ty: t.ty.clone(),
                        data,
                    })
                }
            });
        }
        budget.check()?;
        let allowed = legal(&start)?;
        budget.check()?;
        if !allowed {
            return Err(StartNotLegal(port));
        }
        Ok(start)
    }
}
