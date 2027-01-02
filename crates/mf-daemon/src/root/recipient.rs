//! Private single-emit log. The immutable entry is both the application
//! and the acknowledgment. No worker ever receives the directory.
use mf_types::{
    ObjectType,
    records::{
        Confirmation, DeliveryAuthority, EffectIntent, EffectRole, RecipientEvidence,
        RecipientResult, WorkerEffect,
    },
};
use mf_wire::{MAX_BYTES, MAX_DEPTH};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::Path,
};

type Outcome = Result<RecipientEvidence, RecipientResult>;

// JOIN: the root supplies the current authorized assignment, persisted
// outbox intent and private fixture response. Never construct these from
// the worker's report. Reconciliation needs a separate fresh lease.
pub(super) struct Dispatcher<'a> {
    pub(super) directory: &'a Path,
    pub(super) authority: &'a DeliveryAuthority,
    pub(super) assignment: [u8; 32],
    pub(super) sequence: u64,
    pub(super) pending: &'a EffectIntent,
    pub(super) response: &'a [u8],
}

impl Dispatcher<'_> {
    pub(super) fn deliver(&self, event: &WorkerEffect) -> Outcome {
        let a = self.authority;
        if event.role != EffectRole::Authoritative
            || event.assignment != self.assignment
            || event.execution != a.execution
            || event.attempt != a.attempt
            || event.fence != a.fence
            || event.sequence != self.sequence
            || &event.intent != self.pending
            || self.pending.mapping != a.occurrence_map
            || self.pending.request != a.request
            || self.pending.program != a.program
        {
            return Err(RecipientResult::Conflict);
        }
        let bytes = a
            .encode(MAX_BYTES, MAX_DEPTH)
            .map_err(|_| RecipientResult::Conflict)?;
        let id = *ObjectType::BLOB.id_of(&bytes).as_bytes();
        self.apply(id).unwrap_or(Err(RecipientResult::Uncertain))
    }

    fn apply(&self, id: [u8; 32]) -> io::Result<Outcome> {
        let dir = File::open(self.directory)?;
        let meta = dir.metadata()?;
        let named = fs::symlink_metadata(self.directory)?;
        if !named.is_dir()
            || meta.mode() & 0o077 != 0
            || (meta.dev(), meta.ino()) != (named.dev(), named.ino())
        {
            return Ok(Err(RecipientResult::Uncertain));
        }
        dir.lock()?;
        let path = self.directory.join("entry");
        match fs::symlink_metadata(&path) {
            Ok(meta) => {
                if !meta.is_file() || meta.len() > MAX_BYTES as u64 {
                    return Ok(Err(RecipientResult::Uncertain));
                }
                let mut bytes = Vec::new();
                File::open(path)?
                    .take(MAX_BYTES as u64 + 1)
                    .read_to_end(&mut bytes)?;
                let Ok(evidence) = RecipientEvidence::decode(&bytes, MAX_BYTES, MAX_DEPTH) else {
                    return Ok(Err(RecipientResult::Uncertain));
                };
                if evidence.authority != id
                    || evidence.recipient != self.authority.recipient
                    || evidence.fence != self.authority.fence
                {
                    return Ok(Err(RecipientResult::Conflict));
                }
                // This log holds one confirmed event at position zero.
                if evidence.intent.position != 0
                    || !matches!(&evidence.result, RecipientResult::Confirmed(c) if c.contiguous_position == 0)
                {
                    return Ok(Err(RecipientResult::Uncertain));
                }
                // Only a different event can be waiting for a later position.
                if evidence.intent.occurrence != self.pending.occurrence
                    && self.pending.position != 0
                {
                    return Ok(Err(RecipientResult::Gap));
                }
                if &evidence.intent != self.pending {
                    return Ok(Err(RecipientResult::Conflict));
                }
                dir.sync_all()?;
                return Ok(Ok(evidence));
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
        if self.pending.position != 0 {
            return Ok(Err(RecipientResult::Gap));
        }
        let evidence = RecipientEvidence {
            authority: id,
            recipient: self.authority.recipient,
            intent: self.pending.clone(),
            fence: self.authority.fence,
            result: RecipientResult::Confirmed(Box::new(Confirmation {
                contiguous_position: self.pending.position,
                response: self.response.into(),
            })),
        };
        let Ok(bytes) = evidence.encode(MAX_BYTES, MAX_DEPTH) else {
            return Ok(Err(RecipientResult::Uncertain));
        };
        // Exclusive staging keeps an interrupted attempt uncertain. The
        // link adds the first complete entry and can never replace it.
        let stage = self.directory.join("staging");
        let mut output = OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .open(&stage)?;
        output.write_all(&bytes)?;
        output.sync_all()?;
        fs::hard_link(&stage, path)?;
        fs::remove_file(stage)?;
        dir.sync_all()?;
        Ok(Ok(evidence))
    }
}

#[cfg(test)]
mod tests;
