//! Match the worker job's declared outputs to the candidate before
//! asking the broker to install any of the verified files.
use super::{MaterialiseCommand, PublicationError};
use mf_platform::{broker, supervisor::Output};
use mf_types::{
    ObjectId,
    records::{
        DataManifest, DedupParams, DedupStats, DuplicateKeys, QuarantineShard, Validation,
        ValidationReport,
    },
};
use mf_wire::{Codec, Message, record::NamedObject};
use std::collections::BTreeSet;

/// The caller binds Broker::install_output to the current command and
/// approved licence. Only the broker opens the verified stream.
pub fn install_validation(
    output: &mut Output,
    attempt: u64,
    validation: &Validation,
    install: impl FnMut(&mut Output, &NamedObject, bool) -> broker::Result<ObjectId>,
) -> Result<(), PublicationError> {
    checked(output, attempt, reports(validation), install)
}

type Expected = Vec<(String, [u8; 32])>;

fn reports(validation: &Validation) -> Expected {
    let mut expected = vec![(ValidationReport::NAME.into(), validation.report)];
    if let Some(raw) = &validation.quarantine {
        expected.push((QuarantineShard::NAME.into(), raw.shard));
    }
    expected
}

pub(super) fn install_manifest(
    command: &mut impl MaterialiseCommand,
    manifest: &DataManifest,
    id: ObjectId,
) -> Result<(), PublicationError> {
    let (attempt, mut output) = command.take_output().map_err(PublicationError::Broker)?;
    let mut expected = reports(&manifest.validation);
    expected.extend([
        (DedupParams::NAME.into(), manifest.dedup.parameters),
        (DuplicateKeys::NAME.into(), manifest.dedup.normalized_keys),
        (DedupStats::NAME.into(), manifest.dedup.statistics),
    ]);
    // Many cuts can name the same file. Retain every span in the
    // manifest and install each distinct file once, in first-use order.
    let mut seen = BTreeSet::new();
    for shard in &manifest.shards {
        if seen.insert(shard.content) {
            if expected.len() >= mf_wire::MAX_OBJECTS {
                return Err(PublicationError::Evidence);
            }
            expected.push((ObjectId::from_bytes(shard.content).to_hex(), shard.content));
        }
    }
    expected.push((DataManifest::NAME.into(), *id.as_bytes()));
    checked(&mut output, attempt, expected, |out, item, restricted| {
        command.install_output(out, item, restricted)
    })
}

fn checked(
    output: &mut Output,
    attempt: u64,
    expected: Expected,
    mut install: impl FnMut(&mut Output, &NamedObject, bool) -> broker::Result<ObjectId>,
) -> Result<(), PublicationError> {
    use PublicationError::Evidence;
    if !output.accepted(attempt) {
        return Err(Evidence);
    }
    let codec = Codec::new(mf_wire::MAX_BYTES, mf_wire::MAX_DEPTH, &[mf_wire::JOBS])
        .map_err(|_| Evidence)?;
    let mut raw = output.raw();
    let declarations = loop {
        let frame = codec
            .receive(&mut raw)
            .map_err(|_| Evidence)?
            .ok_or(Evidence)?;
        if let Message::Final(reply) = frame.body {
            break reply.outputs;
        }
    };
    let private = expected
        .iter()
        .find(|(name, _)| name == QuarantineShard::NAME)
        .map(|(_, id)| id);
    if declarations.len() != expected.len()
        || !expected.iter().all(|(name, id)| {
            (name == QuarantineShard::NAME || Some(id) != private)
                && declarations
                    .iter()
                    .any(|item| item.name() == name && item.object() == id)
        })
    {
        return Err(Evidence);
    }
    for (name, id) in expected {
        let item = declarations
            .iter()
            .find(|d| d.name() == name)
            .ok_or(Evidence)?;
        let installed = install(output, item, name == QuarantineShard::NAME)
            .map_err(PublicationError::Broker)?;
        if installed.as_bytes() != &id {
            return Err(PublicationError::WrongObject);
        }
    }
    Ok(())
}
