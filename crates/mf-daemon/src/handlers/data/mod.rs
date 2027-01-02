//! Command handlers for data records and streams.

mod contamination;
mod publication;
mod source;
mod staging;

pub use contamination::{CheckError, ContaminationCheck, Evaluator, QueryScope};
pub use publication::{
    ManifestSpec, MaterialiseCommand, MaterialiseEvidence, PublicationError, materialise,
    read_candidate,
};
pub use source::{Access, RegisteredSource, SourceError, register_source};

pub use staging::install_validation;

#[cfg(test)]
use publication::{check_publishable, check_spec};
#[cfg(test)]
mod tests;
