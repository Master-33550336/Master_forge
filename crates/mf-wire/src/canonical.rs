//! A new worker session starts with no agreement. Never reuse one on reconnect.
use super::{CONTRACTS, Codec, JOBS, Reason};
use mf_types::records::{Record, Set, WorkerAgreement, WorkerOffer};
use std::collections::BTreeSet;

impl Codec {
    fn worker_features(&self) -> Result<(), Reason> {
        if !self.features.contains(&CONTRACTS) || !self.features.contains(&JOBS) {
            return Err(Reason::Required);
        }
        Ok(())
    }

    /// The peer may offer unknown codecs, but must not require any of them.
    pub fn worker_agreement(&self, offer: &WorkerOffer) -> Result<WorkerAgreement, Reason> {
        self.worker_features()?;
        offer.encode(self.bytes, self.depth - 1)?;
        let mut names = BTreeSet::new();
        let mut agreed = Vec::new();
        for entry in &offer.offered.0 {
            if !names.insert(&entry.name) {
                return Err(Reason::Duplicate);
            }
            if Record::schema(&entry.name) == Some(entry.schema) {
                agreed.push(entry.clone());
            }
        }
        if !offer.required.0.iter().all(|v| agreed.contains(v)) {
            return Err(Reason::Required);
        }
        Ok(WorkerAgreement {
            agreed: Set(agreed),
        })
    }

    /// Bind a supported subset of this session's offer, including every requirement.
    pub fn bind_worker(
        &mut self,
        offer: &WorkerOffer,
        reply: &WorkerAgreement,
    ) -> Result<(), Reason> {
        if self.worker.is_some() {
            return Err(Reason::Duplicate);
        }
        let available = self.worker_agreement(offer)?;
        reply.encode(self.bytes, self.depth - 1)?;
        if !reply
            .agreed
            .0
            .iter()
            .all(|v| available.agreed.0.contains(v))
            || !offer.required.0.iter().all(|v| reply.agreed.0.contains(v))
        {
            return Err(Reason::Required);
        }
        self.worker = Some(reply.clone());
        Ok(())
    }

    pub(super) fn check_canonical(&self, bytes: &[u8]) -> Result<(), Reason> {
        if !self.features.contains(&CONTRACTS) {
            return Err(Reason::Required);
        }
        let record = Record::decode(bytes, self.bytes, self.depth - 1)?;
        match &record {
            Record::WorkerOffer(offer) => {
                if self.worker.is_some() {
                    return Err(Reason::Duplicate);
                }
                self.worker_agreement(offer)?;
            }
            Record::WorkerAgreement(reply) => {
                self.worker_features()?;
                if self.worker.is_some() {
                    return Err(Reason::Duplicate);
                }
                if reply
                    .agreed
                    .0
                    .iter()
                    .any(|entry| Record::schema(&entry.name) != Some(entry.schema))
                {
                    return Err(Reason::Required);
                }
            }
            _ => {
                if let Some(worker) = &self.worker {
                    if !worker.agreed.0.iter().any(|v| v.name == record.name()) {
                        return Err(Reason::Required);
                    }
                } else if matches!(
                    record,
                    Record::WorkerEffect(_)
                        | Record::WorkerContinuation(_)
                        | Record::ReferenceRequest(_)
                        | Record::ReferenceCapture(_)
                        | Record::Predict(_)
                        | Record::Loss(_)
                        | Record::JudgeRequest(_)
                        | Record::JudgeResult(_)
                        | Record::QueryRegion(_)
                        | Record::RegionSupport(_)
                        | Record::ImportRequest(_)
                        | Record::ImportResult(_)
                ) {
                    return Err(Reason::Required);
                }
            }
        }
        Ok(())
    }
}
