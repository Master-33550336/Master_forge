//! Command handlers for data records and streams.

mod publication;
mod source;

pub use publication::{
    ManifestSpec, MaterialiseCommand, MaterialiseEvidence, PublicationError, materialise,
    read_candidate,
};
pub use source::{Access, RegisteredSource, SourceError, register_source};

#[cfg(test)]
use publication::{check_publishable, check_spec};
#[cfg(test)]
mod tests;
