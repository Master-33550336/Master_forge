//! The lists and ID pair are separate blob preimages. Manifest order,
//! window eligibility and segment weights require the resolved inputs.
use super::*;
use crate::{ObjectId, ObjectType};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShardError {
    Codec(Reason),
    IndexOutsidePopulation,
    IndexOutOfOrder,
}

impl std::fmt::Display for ShardError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Codec(reason) => reason.fmt(f),
            Self::IndexOutsidePopulation => f.write_str(
                "IndexOutsidePopulation: use zero-based indices below the population size.",
            ),
            Self::IndexOutOfOrder => f.write_str(
                "IndexOutOfOrder: supply each eligible index once in increasing numeric order.",
            ),
        }
    }
}

impl std::error::Error for ShardError {}

impl From<Reason> for ShardError {
    fn from(reason: Reason) -> Self {
        Self::Codec(reason)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ComponentPopulation {
    pub population: Vec<PopulationEntry>,
    pub index_table: Vec<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EncodedComponent {
    pub population: Vec<u8>,
    pub index_table: Vec<u8>,
    pub component: Vec<u8>,
}

impl EncodedComponent {
    /// Blob ID of the bare pair of population and table IDs.
    pub fn identity(&self) -> ObjectId {
        ObjectType::BLOB.id_of(&self.component)
    }
}

impl ComponentPopulation {
    pub(super) fn check_indices(indices: &[u64], size: u64) -> Result<(), ShardError> {
        let mut previous = None;
        for &index in indices {
            if index >= size {
                return Err(ShardError::IndexOutsidePopulation);
            }
            if previous.is_some_and(|prior| prior >= index) {
                return Err(ShardError::IndexOutOfOrder);
            }
            previous = Some(index);
        }
        Ok(())
    }

    /// Apply the byte and depth limits to each blob separately.
    pub fn encode(&self, limit: usize, depth: usize) -> Result<EncodedComponent, ShardError> {
        Self::check_indices(&self.index_table, self.population.len() as u64)?;
        let population = encode(&self.population, limit, depth)?;
        let index_table = encode(&self.index_table, limit, depth)?;
        let ids = ComponentIds {
            population: *ObjectType::BLOB.id_of(&population).as_bytes(),
            index_table: *ObjectType::BLOB.id_of(&index_table).as_bytes(),
        };
        Ok(EncodedComponent {
            population,
            index_table,
            component: encode(&ids, limit, depth)?,
        })
    }

    /// Check both lists. Recompute and compare the IDs before using a segment.
    pub fn decode(
        population: &[u8],
        index_table: &[u8],
        limit: usize,
        depth: usize,
    ) -> Result<Self, ShardError> {
        if population.len() > limit || index_table.len() > limit {
            return Err(Reason::Size.into());
        }
        let value = Self {
            population: Vec::read(population, depth)?,
            index_table: Vec::read(index_table, depth)?,
        };
        Self::check_indices(&value.index_table, value.population.len() as u64)?;
        Ok(value)
    }
}
