//! Match the validation job's declared outputs to the candidate before
//! asking the broker to install any of the verified files.
use super::PublicationError;
use mf_platform::{broker, supervisor::Output};
use mf_types::{
    ObjectId,
    records::{QuarantineShard, Validation, ValidationReport},
};
use mf_wire::{Codec, Message, record::NamedObject};

/// The caller binds Broker::install_output to the current command and
/// approved licence. Only the broker opens the verified stream.
pub fn install_validation(
    output: &mut Output,
    attempt: u64,
    validation: &Validation,
    mut install: impl FnMut(&mut Output, &NamedObject, bool) -> broker::Result<ObjectId>,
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
        let item = declarations
            .iter()
            .find(|d| d.name() == name)
            .ok_or(Evidence)?;
        let installed = install(output, item, restricted).map_err(PublicationError::Broker)?;
        if installed.as_bytes() != &id {
            return Err(PublicationError::WrongObject);
        }
    }
    Ok(())
}
