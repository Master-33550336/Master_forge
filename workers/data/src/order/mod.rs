//! Supplied order records. A valid encoding identifies the record, without
//! granting access or establishing links to the rest of a trajectory.
mod codec;
mod links;
mod tickets;
pub use links::OrderLinks;
use mf_types::{ObjectId, ObjectType};
use std::{collections::BTreeMap, fmt};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    Invalid(&'static str),
    Duplicate(usize, usize),
    Limit,
}
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Invalid(field) => write!(
                f,
                "Invalid order record. Check {field} against the supplied order."
            ),
            Self::Duplicate(a, b) => write!(
                f,
                "Components at entries {a} and {b} repeat one identity. Supply one combined weight."
            ),
            Self::Limit => f.write_str(
                "Order exceeds the byte or arithmetic limit. Check the sizes and budget.",
            ),
        }
    }
}
impl std::error::Error for Error {}
type Result<T> = std::result::Result<T, Error>;
fn require(condition: bool, field: &'static str) -> Result<()> {
    if condition {
        Ok(())
    } else {
        Err(Error::Invalid(field))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tail {
    Drop,
    Pad(u64),
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Window {
    pub length: u64,
    pub stride: u64,
    pub context: u64,
    pub horizon: u64,
    pub alignment: u64,
    pub scored: Vec<u64>,
    pub tail: Tail,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Unit {
    Window(Window),
    WholeRecord,
    CarriedSequence(u64),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reset {
    PerUnit,
    Carried,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Permutation {
    Sequential,
    Shuffled,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Bounds {
    pub max_weight: u64,
    pub max_units: u64,
    pub max_sort_bytes: u64,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OrderProgram {
    pub manifests: Vec<ObjectId>,
    pub unit: Unit,
    pub reset: Reset,
    pub permutation: Permutation,
    pub bounds: Bounds,
    pub planned_updates: u64,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Component {
    pub identity: ObjectId,
    pub index_table: ObjectId,
    pub units: u64,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stage {
    pub start: u64,
    pub end: u64,
    pub batch: u64,
    pub weights: Vec<u64>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Segment {
    pub program: ObjectId,
    pub index: u64,
    pub predecessor: Option<ObjectId>,
    pub plan_revision: u64,
    pub decision: Option<ObjectId>,
    pub branch: u64,
    pub predecessor_cut: Option<ObjectId>,
    pub boundary: u64,
    pub components: Vec<Component>,
    pub stages: Vec<Stage>,
    pub counters: Vec<(u64, u64)>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Boundary {
    Zero,
    InstalledInput(ObjectId),
    CommittedCut(ObjectId),
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OrderCursor {
    pub program: ObjectId,
    pub chain: Vec<ObjectId>,
    pub seed: u64,
    pub boundary: Boundary,
    pub k: u64,
    pub i: u64,
    pub counters: Vec<(u64, u64, u64)>,
    pub world: u64,
    pub carry: Option<ObjectId>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Curriculum {
    pub order: ObjectId,
    pub segments: Vec<ObjectId>,
    pub rules: Vec<ObjectId>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OrderRecord {
    Program(OrderProgram),
    Segment(Segment),
    Cursor(OrderCursor),
    Curriculum(Curriculum),
}

fn ascending<T: Ord>(items: &[T]) -> bool {
    items.windows(2).all(|v| v[0] < v[1])
}

impl OrderProgram {
    fn check(&self) -> Result<()> {
        require(
            !self.manifests.is_empty() && ascending(&self.manifests),
            "the nonempty manifest set",
        )?;
        match &self.unit {
            Unit::Window(w) => {
                require(
                    w.length != 0 && w.stride != 0 && w.alignment != 0,
                    "window length, stride and alignment",
                )?;
                require(
                    ascending(&w.scored) && w.scored.last().is_some_and(|&s| s < w.length),
                    "scored positions",
                )?;
            }
            Unit::WholeRecord => {}
            Unit::CarriedSequence(chunk) => require(*chunk != 0, "the carried chunk size")?,
        }
        let b = self.bounds;
        require((1..1 << 62).contains(&b.max_weight), "maximum weight")?;
        require(
            b.max_units != 0 && u128::from(b.max_units) * 40 <= u128::from(b.max_sort_bytes),
            "unit and sort limits",
        )?;
        require(self.planned_updates != 0, "planned updates")
    }
}
impl Segment {
    fn check(&self) -> Result<()> {
        let first = self.index == 0;
        require(first == self.predecessor.is_none(), "the preceding segment")?;
        require(first == self.decision.is_none(), "the segment decision")?;
        require(
            first == self.predecessor_cut.is_none(),
            "the predecessor cut",
        )?;
        require(first == (self.boundary == 0), "the effective boundary")?;
        require(!first || self.branch == 0, "the initial branch")?;
        require(!first || self.counters.is_empty(), "the initial counters")?;
        require(!self.components.is_empty(), "the component list")?;
        let mut seen = BTreeMap::new();
        for (i, c) in self.components.iter().enumerate() {
            if let Some(n) = seen.insert(c.identity, i) {
                return Err(Error::Duplicate(n, i));
            }
        }
        require(!self.stages.is_empty(), "the stage list")?;
        let mut next = self.boundary;
        for stage in &self.stages {
            require(
                stage.start == next && stage.end > stage.start,
                "adjacent stage ranges",
            )?;
            require(stage.batch != 0, "global batch size")?;
            require(
                stage.weights.len() == self.components.len(),
                "one weight per component",
            )?;
            require(
                stage.weights.iter().any(|&w| w != 0),
                "nonzero stage weights",
            )?;
            require(
                stage
                    .weights
                    .iter()
                    .zip(&self.components)
                    .all(|(&w, c)| w == 0 || c.units != 0),
                "the weights of empty components (use zero)",
            )?;
            next = stage.end;
        }
        Ok(())
    }
}
impl OrderRecord {
    fn check(&self) -> Result<()> {
        match self {
            Self::Program(p) => p.check(),
            Self::Segment(s) => s.check(),
            Self::Cursor(c) => {
                require(!c.chain.is_empty(), "the cursor chain")?;
                require(c.world > 0, "the world size")
            }
            Self::Curriculum(c) => {
                require(!c.segments.is_empty(), "the initial chain")?;
                require(ascending(&c.rules), "the sorted set of permitted rules")
            }
        }
    }
    pub fn id(&self, limit: usize) -> Result<ObjectId> {
        Ok(ObjectType::BLOB.id_of(&self.encode(limit)?))
    }
}

#[cfg(test)]
mod ticket_tests;
