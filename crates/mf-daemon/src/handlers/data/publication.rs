//! Candidate checks before broker publication and on reuse. This module
//! accepts only metadata and hashes, never the source or quarantine bytes.
use super::{Access, SourceError, register_source};
use mf_platform::{broker, supervisor::Output};
use mf_types::records::{
    AcceptedRow, Completeness, DataManifest, DataSource, OrderedSchema, Validation,
    ValidationReport,
};
use mf_types::{ObjectId, ObjectType};
use mf_wire::record::NamedObject;
use std::fmt;

pub use mf_types::records::ManifestSpec;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PublicationError {
    Broker(broker::Error),
    Source(SourceError),
    WrongObject,
    Malformed,
    Evidence,
    Spec,
    Version,
    Licence,
    Incomplete,
    Eligibility,
    Tolerance,
}

impl fmt::Display for PublicationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Broker(reason) => return reason.fmt(f),
            Self::Source(reason) => return reason.fmt(f),
            Self::WrongObject => "Published object differs from the checked manifest. Reconcile the job receipt.",
            Self::Malformed => "Invalid manifest. Check its format, counts and input limits.",
            Self::Evidence => "Manifest differs from its evidence. Recheck the schema, rows and validation report.",
            Self::Spec => "Manifest differs from the approved inputs. Rebuild from the approved specification.",
            Self::Version => "A transform has no version. Record the version used to prepare the data.",
            Self::Licence => "The manifest omits source rights. Supply all inherited licences.",
            Self::Incomplete => "Input ended before completion. Supply all source bytes.",
            Self::Eligibility => "Invalid eligible count. Verify the eligible accepted records.",
            Self::Tolerance => "Too many quarantined rows. Inspect the validation report before retrying.",
        })
    }
}
impl std::error::Error for PublicationError {}

pub(super) fn check_spec(
    spec: &ManifestSpec,
    manifest: &DataManifest,
) -> Result<(), PublicationError> {
    if spec.sources != manifest.sources
        || spec.transforms != manifest.transforms
        || spec.framing != manifest.framing
        || spec.ordered_schema != manifest.ordered_schema
        || spec.normalization != manifest.normalization
        || spec.supplied_order != manifest.supplied_order
        || spec.tolerance != manifest.validation.tolerance
        || spec.shard_plan != manifest.shard_plan
    {
        return Err(PublicationError::Spec);
    }
    if spec.transforms.iter().any(|step| step.version.is_empty()) {
        return Err(PublicationError::Version);
    }
    for source in &spec.sources.0 {
        let licence = source.licence.ok_or(PublicationError::Licence)?;
        if manifest.licence_set.0.binary_search(&licence).is_err() {
            return Err(PublicationError::Licence);
        }
    }
    Ok(())
}

/// The canonical decoder has checked totals, reasons, quarantine presence
/// and the fraction. Reject incomplete and ineligible inputs independently.
pub(super) fn check_publishable(v: &Validation, eligible: u64) -> Result<(), PublicationError> {
    if v.completeness != Completeness::Complete {
        return Err(PublicationError::Incomplete);
    }
    if v.framed == 0 || eligible == 0 || eligible > v.accepted {
        return Err(PublicationError::Eligibility);
    }
    if u128::from(v.quarantined) * u128::from(v.tolerance.denominator)
        > u128::from(v.tolerance.numerator) * u128::from(v.framed)
    {
        return Err(PublicationError::Tolerance);
    }
    Ok(())
}

/// Trusted measurements in supplied order, independent of the proposed spans.
/// The worker retains the raw payloads.
pub struct MaterialiseEvidence<'a> {
    pub eligible: u64,
    pub report: Vec<u8>,
    pub ordered_schema: Vec<u8>,
    pub accepted: Vec<AcceptedRow<'a>>,
}

/// Decode under the call's limits. This neither publishes the candidate nor
/// authorizes a read. The caller must resolve its evidence and current rights.
pub fn read_candidate<'a>(
    spec: &ManifestSpec,
    bytes: &[u8],
    verify: impl FnOnce(&DataManifest) -> broker::Result<MaterialiseEvidence<'a>>,
    limit: usize,
    depth: usize,
) -> Result<DataManifest, PublicationError> {
    let manifest =
        DataManifest::decode(bytes, limit, depth).map_err(|_| PublicationError::Malformed)?;
    check_spec(spec, &manifest)?;
    let v = &manifest.validation;
    if v.completeness != Completeness::Complete {
        return Err(PublicationError::Incomplete);
    }
    let MaterialiseEvidence {
        eligible,
        report: bytes,
        ordered_schema,
        accepted,
    } = verify(&manifest).map_err(PublicationError::Broker)?;
    if ObjectType::BLOB.id_of(&bytes).as_bytes() != &v.report
        || ObjectType::BLOB.id_of(&ordered_schema).as_bytes() != &spec.ordered_schema
    {
        return Err(PublicationError::Evidence);
    }
    let schema = OrderedSchema::decode(&ordered_schema, limit, depth)
        .map_err(|_| PublicationError::Evidence)?;
    manifest
        .check_shards(spec, &schema.kind, accepted)
        .map_err(|_| PublicationError::Evidence)?;
    let report =
        ValidationReport::decode(&bytes, limit, depth).map_err(|_| PublicationError::Evidence)?;
    if report.ordered_schema != manifest.ordered_schema
        || !report.input_complete
        || report.framed != v.framed
        || report.accepted != v.accepted
        || report.rejected != v.rejected
        || report.quarantined != v.quarantined
        || report.reasons != v.reasons
    {
        return Err(PublicationError::Evidence);
    }
    check_publishable(v, eligible)?;
    Ok(manifest)
}

/// JOIN: L1 composition root facade. One short-lived command, with fresh
/// authorization at every operation, including publication inside the writer.
pub trait MaterialiseCommand {
    /// Resolve the source through the connector and the current purpose registry.
    fn observe(&mut self, source: &DataSource) -> broker::Result<(DataSource, Access<'_>)>;
    /// Run the fenced job and return only the captured manifest bytes.
    fn prepare(&mut self, spec: &ManifestSpec) -> broker::Result<Vec<u8>>;
    /// Resolve captured evidence and verify shard and duplicate evidence against the accepted rows.
    fn verify_evidence(
        &mut self,
        manifest: &DataManifest,
    ) -> broker::Result<MaterialiseEvidence<'_>>;
    /// Take this job's verified output together with the command's current attempt.
    fn take_output(&mut self) -> broker::Result<(u64, Output)>;
    /// Call Broker::install_output with the current grant and approved licence.
    fn install_output(
        &mut self,
        output: &mut Output,
        item: &NamedObject,
        restricted: bool,
    ) -> broker::Result<ObjectId>;
    /// Publish these exact bytes under the current attempt and request.
    fn publish(&mut self, bytes: &[u8]) -> broker::Result<ObjectId>;
}

fn check_sources(
    spec: &ManifestSpec,
    command: &mut impl MaterialiseCommand,
) -> Result<(), PublicationError> {
    for source in &spec.sources.0 {
        let (observed, access) = command.observe(source).map_err(PublicationError::Broker)?;
        register_source(source.clone(), &observed)
            .and_then(|registered| registered.check(&observed, &access))
            .map_err(PublicationError::Source)?;
    }
    Ok(())
}

/// A job can outlive its original source approval. Reopen the binding
/// after the job and evidence checks, before asking the writer to commit.
pub fn materialise(
    spec: &ManifestSpec,
    command: &mut impl MaterialiseCommand,
    limit: usize,
    depth: usize,
) -> Result<ObjectId, PublicationError> {
    check_sources(spec, command)?;
    let bytes = command.prepare(spec).map_err(PublicationError::Broker)?;
    let borrowed = &mut *command;
    let manifest = read_candidate(
        spec,
        &bytes,
        move |m| borrowed.verify_evidence(m),
        limit,
        depth,
    )?;
    check_sources(spec, command)?;
    let expected = ObjectType::BLOB.id_of(&bytes);
    super::staging::install_manifest(command, &manifest, expected)?;
    check_sources(spec, command)?;
    let published = command.publish(&bytes).map_err(PublicationError::Broker)?;
    if published != expected {
        return Err(PublicationError::WrongObject);
    }
    Ok(published)
}
