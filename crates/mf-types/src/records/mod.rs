//! Typed contract data. Encoding checks local structure only. Resolve references,
//! check authority and re-evaluate policy separately before use.
//! Regenerate declarations with `python3 crates/mf-types/generate_records.py --write`.
mod adoption;
pub use adoption::{AdoptionError, DirectoryObservation};
#[cfg(test)]
mod adoption_vectors;
mod codec;
mod recipe;
pub use recipe::RecipeError;
#[cfg(test)]
mod recipe_tests;
#[cfg(test)]
mod recipe_vectors;
mod shard_plan;
pub use shard_plan::AcceptedRow;
#[cfg(test)]
mod shard_plan_tests;
mod shards;
pub use shards::{ComponentPopulation, EncodedComponent, ShardError};
#[cfg(test)]
mod shard_vectors;
#[cfg(test)]
mod shards_tests;
use crate::Reason;
use codec::{Fields, Value, Writer, descend, encode, tag};
pub use codec::{NonEmpty, Set};

macro_rules! literal {
    ($name:ident, $bytes:expr) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub struct $name;
        impl $name {
            pub const BYTES: &'static [u8] = $bytes;
        }
        impl Value for $name {
            fn read(b: &[u8], _: usize) -> Result<Self, Reason> {
                if b != Self::BYTES {
                    return Err(Reason::Malformed);
                }
                Ok(Self)
            }
            fn write(&self, w: &mut Writer, _: usize) -> Result<(), Reason> {
                w.put(Self::BYTES)
            }
        }
    };
}
literal!(False, &[0]);

macro_rules! structure {
    ($name:ident, $version:expr, $count:literal, $($field:ident: $ty:ty),+ $(,)?) => {
        #[derive(Clone, Debug, PartialEq)]
        pub struct $name { $(pub $field: $ty),+ }
        impl Value for $name {
            fn read(bytes:&[u8],depth:usize)->Result<Self,Reason>{
                let depth=descend(depth)?;
                let mut fields=Fields::exact(bytes,$count)?;
                let version:Option<&str>=$version;
                if let Some(name)=version && fields.take()?!=name.as_bytes(){return Err(Reason::Version);}
                let result=Self{$($field:fields.field(depth)?),+};
                fields.end()?;
                local_check!($name,result);
                Ok(result)
            }
            fn write(&self,w:&mut Writer,depth:usize)->Result<(),Reason>{
                let depth=descend(depth)?;
                local_check!($name,self);
                w.count($count)?;
                let version:Option<&str>=$version;
                if let Some(name)=version { w.version(name)?; }
                $(w.field(&self.$field,depth)?;)+
                Ok(())
            }
        }
    };
}

macro_rules! local_check {
    (ShardPlan,$v:expr) => {
        $v.check()?
    };
    (DataManifest,$v:expr) => {
        $v.check_cuts()?
    };
    (Purpose,$v:expr) => {
        $v.check().map_err(|e| match e {
            RecipeError::UnknownPurposeText => Reason::UnknownPurposeText,
            RecipeError::UnknownPurposeId => Reason::UnknownPurposeId,
            RecipeError::PurposeMismatch => Reason::PurposeMismatch,
            _ => Reason::Malformed,
        })?
    };
    (Normalization,$v:expr) => {
        $v.check().map_err(|_| Reason::UnknownNormalization)?
    };
    (OrderedSchema,$v:expr) => {
        if matches!(&$v.kind, SchemaKind::Fields(names) if names.0.is_empty()) {
            return Err(Reason::EmptyFields);
        }
    };
    (SuppliedOrder,$v:expr) => {
        $v.check_unique().map_err(|_| Reason::Duplicate)?
    };
    (DedupStats,$v:expr) => {
        if $v.unique.checked_add($v.repeats) != Some($v.accepted) {
            return Err(Reason::Malformed);
        }
    };
    (Fraction,$v:expr) => {
        if $v.denominator == 0 || $v.numerator > $v.denominator {
            return Err(Reason::Malformed);
        }
    };
    (ValidationReport,$v:expr) => {
        $v.check_fields()?
    };
    (QuarantineRow,$v:expr) => {
        $v.check_fields()?
    };
    (Validation,$v:expr) => {
        $v.check_fields()?
    };
    (InputSlice,$v:expr) => {
        if $v.start >= $v.end {
            return Err(Reason::Malformed);
        }
    };
    (CutManifest,$v:expr) => {
        super::ranges(&$v.ranges)?
    };
    (ComparisonRequest,$v:expr) => {
        if $v.generator_version == 0
            || !$v
                .cases
                .0
                .is_sorted_by(|a, b| (a.case, a.repeat) < (b.case, b.repeat))
        {
            return Err(Reason::Malformed);
        }
    };
    (ComparisonWorkload,$v:expr) => {
        if !$v.population.is_sorted_by(|a, b| a.key < b.key) {
            return Err(Reason::Malformed);
        }
    };
    ($name:ident,$v:expr) => {};
}

macro_rules! alternatives {
    ($name:ident, $($n:literal => $case:ident $(($var:ident:$ty:ty))?),+ $(,)?) => {
        #[derive(Clone,Debug,PartialEq)]
        pub enum $name { $($case $(($ty))?),+ }
        impl Value for $name {
            fn read(bytes:&[u8],depth:usize)->Result<Self,Reason>{
                let _child=descend(depth)?;
                let (tag,bytes)=tag(bytes)?;
                let mut fields=Fields::new(bytes)?;
                let value=match tag {
                    $($n=>Self::$case $((alternatives!(@read $name, $case, $ty, fields, _child)))?,)+
                    _=>return Err(Reason::UnknownEnum),
                };
                fields.end()?;
                Ok(value)
            }
            fn write(&self,w:&mut Writer,depth:usize)->Result<(),Reason>{
                let _child=descend(depth)?;
                match self {
                    $(Self::$case $(($var))? => {
                        w.put(&($n as u32).to_le_bytes())?;
                        alternatives!(@payload w, _child $(,$var)?)
                    }),+
                }
            }
        }
    };
    (@payload $w:ident,$d:ident,$v:ident) => {{ $w.count(1)?; $w.field($v,$d) }};
    // Let OrderedSchema report an empty list by name. Other list and
    // framing errors retain their original codec reasons.
    (@read SchemaKind, Fields, $ty:ty, $fields:ident, $d:ident) => {
        <$ty>::read_required($fields.take()?, $d, Reason::EmptyFields)?
    };
    (@read $name:ident, $case:ident, $ty:ty, $fields:ident, $d:ident) => {
        $fields.field::<$ty>($d)?
    };
    (@payload $w:ident,$d:ident) => { $w.count(0) };
}

// Standalone versioned records share names with existing nested tuples.
macro_rules! wire_name {
    (PreviewRecord) => {
        "Preview@1"
    };
    (ConsentRecord) => {
        "Consent@1"
    };
    (QuarantineShard) => {
        "Quarantine@1"
    };
    ($name:ident) => {
        concat!(stringify!($name), "@1")
    };
}

macro_rules! messages {
    ($($name:ident => $schema:ident),+ $(,)?)=>{
        /// The closed set of message types for the canonical frame.
        #[derive(Clone,Debug,PartialEq)]
        pub enum Record { $($name(Box<$name>)),+ }
        impl Record {
            pub fn decode(bytes:&[u8],limit:usize,depth:usize)->Result<Self,Reason>{
                if bytes.len()>limit {return Err(Reason::Size);}
                let version=Fields::new(bytes)?.take()?;
                match std::str::from_utf8(version).map_err(|_|Reason::Version)? {
                    $($name::NAME => $name::decode(bytes,limit,depth).map(Self::from),)+
                    _=>Err(Reason::Version)
                }
            }
            pub fn encode(&self,limit:usize,depth:usize)->Result<Vec<u8>,Reason>{
                match self {$(Self::$name(v)=>v.encode(limit,depth)),+}
            }
            pub fn name(&self)->&'static str {
                match self {$(Self::$name(_)=>$name::NAME),+}
            }
            pub fn schema(name:&str)->Option<[u8;32]>{
                match name { $($name::NAME=>Some($schema),)+_=>None }
            }
        }
        $(impl From<$name> for Record {
            fn from(v:$name)->Self{Self::$name(Box::new(v))}
        }
        impl $name {
            pub const NAME:&'static str=wire_name!($name);
            pub const SCHEMA:[u8;32]=$schema;
            pub fn decode(bytes:&[u8],limit:usize,depth:usize)->Result<Self,Reason>{
                if bytes.len()>limit {return Err(Reason::Size);}
                Self::read(bytes,depth)
            }
            pub fn encode(&self,limit:usize,depth:usize)->Result<Vec<u8>,Reason>{
                encode(self,limit,depth)
            }
        })+
    };
}

mod generated {
    use super::*;
    include!("schemas.rs");
    include!("generated.rs");
}
pub use generated::*;

impl Validation {
    fn check_fields(&self) -> Result<(), Reason> {
        if self.quarantined > 0 && self.quarantine.is_none() {
            return Err(Reason::Malformed);
        }
        self.reasons
            .check_counts(self.framed, self.accepted, self.rejected, self.quarantined)
    }
}

impl Set<ReasonCount> {
    fn check_counts(
        &self,
        framed: u64,
        accepted: u64,
        rejected: u64,
        quarantined: u64,
    ) -> Result<(), Reason> {
        let total = accepted
            .checked_add(rejected)
            .and_then(|n| n.checked_add(quarantined));
        if total != Some(framed) {
            return Err(Reason::Malformed);
        }
        let mut sums = [0u64; 2];
        let mut seen = std::collections::BTreeSet::new();
        for reason in &self.0 {
            let i = usize::from(matches!(reason.disposition, Disposition::Quarantined));
            if !seen.insert((i, &reason.reason)) {
                return Err(Reason::Duplicate);
            }
            sums[i] = sums[i].checked_add(reason.count).ok_or(Reason::Malformed)?;
        }
        if sums != [rejected, quarantined] {
            return Err(Reason::Malformed);
        }
        Ok(())
    }
}
fn ranges(ranges: &[RowRange]) -> Result<(), Reason> {
    let mut next = 0;
    for r in ranges {
        if r.start != next || r.end <= r.start {
            return Err(Reason::Malformed);
        }
        next = r.end;
    }
    Ok(())
}

fn identity(domain: &str, schema: [u8; 32], bytes: &[u8]) -> [u8; 32] {
    let mut h = blake3::Hasher::new_derive_key(domain);
    h.update(&2u64.to_le_bytes());
    for part in [schema.as_slice(), bytes] {
        h.update(&(part.len() as u64).to_le_bytes());
        h.update(part);
    }
    *h.finalize().as_bytes()
}

/// Hash the raw policy definition bytes, before any conversion to text.
pub fn policy_id(definition: &[u8]) -> [u8; 32] {
    identity("w1 policy/1", POLICY_SCHEMA, definition)
}

impl Arithmetic {
    pub fn schedule_id(&self, limit: usize, depth: usize) -> Result<[u8; 32], Reason> {
        Ok(identity(
            "w1 arithmetic/1",
            Self::SCHEMA,
            &self.encode(limit, depth)?,
        ))
    }
}
impl Program {
    pub fn program_id(&self, limit: usize, depth: usize) -> Result<[u8; 32], Reason> {
        if self.schedule_id != self.arithmetic.schedule_id(limit, depth)? {
            return Err(Reason::Digest);
        }
        Ok(identity(
            "w1 program/1",
            Self::SCHEMA,
            &self.encode(limit, depth)?,
        ))
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod adoption_tests;
