//! Byte commitments for the pinned air-se/3 profile. Structural inspection
//! grants no right to use a definition, execute a graph or publish a record.
use std::sync::LazyLock;
mod wire;
pub use wire::Value;

const GRAMMAR: &str = include_str!("../../../schemas/air-se3/v1.toml");
const RULES: &[u8] = include_bytes!("../../../schemas/air-se3/README.md");
pub const PROFILE: &str = "air-se/3";
pub type Digest = [u8; 32];
pub fn schema() -> &'static Digest {
    static ID: LazyLock<Digest> = LazyLock::new(|| {
        blake3::derive_key("w1 air-se/3 schema", &tuple(&[GRAMMAR.as_bytes(), RULES]))
    });
    &ID
}
// A byte identifies an operation, but not an occurrence in a loop or scan.
// The first component is the check itself, followed by its enclosing sites.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RuleSite {
    Member(usize),
    Iteration(usize),
    Round(usize),
    View(usize),
    Range,
    Check(&'static str),
    Scalar(usize),
    Reduction,
    Repeat,
    EmitCount,
    Instruction(usize),
    Child(usize),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error {
    pub name: &'static str,
    pub reason: &'static str,
    pub offset: usize,
    pub(crate) place: Vec<RuleSite>,
    pub source: Option<Box<crate::v3_types::Refusal>>,
}
impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if let Some(source) = &self.source {
            if self.offset != 0 {
                write!(f, "at byte {}: ", self.offset)?;
            }
            return source.fmt(f);
        }
        write!(
            f,
            "{} at byte {} ({}), check the record against {}",
            self.name, self.offset, self.reason, PROFILE
        )
    }
}
impl std::error::Error for Error {}
impl Error {
    fn site(mut self, site: RuleSite) -> Self {
        self.place.push(site);
        self
    }

    /// Keep the innermost place. Assembled records have no envelope offset.
    fn at(mut self, bytes: Option<&[u8]>, part: &[u8]) -> Self {
        if self.offset == 0
            && let Some(bytes) = bytes
        {
            self.offset = part.as_ptr() as usize - bytes.as_ptr() as usize;
        }
        self
    }
}
type Result<T> = std::result::Result<T, Error>;
fn error(name: &'static str, reason: &'static str) -> Error {
    Error {
        name,
        reason,
        offset: 0,
        place: vec![],
        source: None,
    }
}
fn malformed(reason: &'static str) -> Error {
    error("Malformed", reason)
}
fn limit() -> Error {
    error("LimitExceeded", "count or length")
}

fn tuple(fields: &[&[u8]]) -> Vec<u8> {
    let mut v = (fields.len() as u64).to_le_bytes().to_vec();
    for b in fields {
        v.extend_from_slice(&(b.len() as u64).to_le_bytes());
        v.extend_from_slice(b);
    }
    v
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[repr(u32)]
pub enum Tag {
    Meaning = 0,
    Parameter = 1,
    Node = 2,
    Region = 3,
}
impl Tag {
    fn name(self) -> &'static str {
        match self {
            Self::Meaning => "meaning",
            Self::Parameter => "parameter",
            Self::Node => "node",
            Self::Region => "region",
        }
    }
    fn hash(self, bytes: &[u8]) -> Digest {
        blake3::derive_key(&format!("w1 air-se/3 {}", self.name()), bytes)
    }
}

/// A hash input with checked field encodings. References and rights are
/// checked separately on the entire exchange.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Record {
    tag: Tag,
    digest: Digest,
    bytes: Vec<u8>,
}
impl Record {
    /// Fields in schema order after the implicit, pinned schema digest.
    pub fn encode(tag: Tag, fields: &[&[u8]]) -> Result<Self> {
        let max = wire::limit_named("preimage_bytes");
        let mut size = 48u64;
        for field in fields {
            size = size
                .checked_add(8)
                .and_then(|n| n.checked_add(field.len() as u64))
                .ok_or_else(limit)?;
            if size > max {
                return Err(limit());
            }
        }
        let mut data = vec![schema().as_slice()];
        data.extend_from_slice(fields);
        let bytes = tuple(&data);
        Value::read(tag.name(), &bytes)?;
        Ok(Self {
            tag,
            digest: tag.hash(&bytes),
            bytes,
        })
    }
    pub fn digest(&self) -> &Digest {
        &self.digest
    }
    pub fn tag(&self) -> Tag {
        self.tag
    }
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }
}

mod exchange;
pub use exchange::{Exchange, assemble, inspect};

mod boundary;
pub use boundary::{BoundaryBytes, signature_v3, state_spec_v3};

mod registry;
pub use registry::primitive;

pub use registry::meaning;

mod policy;
pub use policy::{Codec, Pin};

mod admission;
mod decode;
pub use admission::{
    Approvals, Input, Node, Program, ProofError, ProofReader, Region, RegionSummary, read_program,
    read_regions, read_with_approvals,
};
mod inventory;
pub use inventory::External;
mod view;
