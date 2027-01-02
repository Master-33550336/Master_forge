//! Match the validation job's declared outputs to the candidate before
//! forwarding any of the supervisor's verified, length-bounded streams.
use super::PublicationError;
use mf_platform::{broker, supervisor::Output};
use mf_types::{
    ObjectId,
    records::{QuarantineShard, Validation, ValidationReport},
};
use mf_wire::{Codec, Message};
use std::io::Read;

/// JOIN: broker install of verified staged outputs. Only the installer
/// receives the stream. The handler keeps names and object IDs.
pub fn install_validation(
    output: &mut Output,
    attempt: u64,
    validation: &Validation,
    mut install: impl FnMut(&str, ObjectId, bool, &mut dyn Read) -> broker::Result<ObjectId>,
) -> Result<(), PublicationError> {
    use PublicationError::Evidence;
    if !output.accepted(attempt) {
        return Err(Evidence);
    }
    let expected = std::iter::once((ValidationReport::NAME, validation.report, false)).chain(
        validation
            .quarantine
            .as_ref()
            .map(|q| (QuarantineShard::NAME, q.shard, true)),
    );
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
    if declarations.len() != expected.clone().count()
        || !expected.clone().all(|(name, id, _)| {
            declarations
                .iter()
                .any(|d| d.name() == name && d.object() == id)
        })
    {
        return Err(Evidence);
    }
    for (name, id, restricted) in expected {
        let (verified, mut reader) = output.staged(name).map_err(|_| Evidence)?;
        if verified.as_bytes() != &id {
            return Err(Evidence);
        }
        let installed =
            install(name, verified, restricted, &mut reader).map_err(PublicationError::Broker)?;
        if installed != verified {
            return Err(PublicationError::WrongObject);
        }
    }
    Ok(())
}
