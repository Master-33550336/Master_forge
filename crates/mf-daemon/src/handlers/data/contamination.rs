//! Only references enter the intent. The evaluator owns the query, its
//! coverage and the meaning of the opaque verdict.
use mf_types::{
    ObjectId, ObjectType,
    records::{ContaminationRequest, DataManifest, EvalReceiptRef, NonEmpty},
};
use std::fmt;

/// References from the approved query, in the registered order.
pub struct QueryScope {
    pub eval_set_refs: NonEmpty<[u8; 32]>,
    pub records: [u8; 32],
    pub eligible_starts: [u8; 32],
    pub query: [u8; 32],
}

/// JOIN: wave 5 trusted evaluator. Check the distinct query grant, both
/// data identities, scope and current source rights. Only request may spend
/// a look. Verify checks the issuer and binds the complete request to its
/// receipt. Withhold confirmation for an incomplete negative.
pub trait Evaluator {
    fn authorized(&mut self, request: &ContaminationRequest) -> bool;
    fn request(&mut self, request: &ContaminationRequest) -> Option<EvalReceiptRef>;
    fn verify(&mut self, request: &ContaminationRequest, receipt: &EvalReceiptRef) -> bool;
}

#[derive(Debug, PartialEq, Eq)]
pub enum CheckError {
    Scope,
    Permission,
    Unknown,
}

impl fmt::Display for CheckError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Scope => {
                "Request differs from its inputs. Check the manifest, set references and limits."
            }
            Self::Permission => "Query unavailable. Check current rights with the evaluator.",
            Self::Unknown => "No confirmed result. Reconcile the receipt with the evaluator.",
        })
    }
}
impl std::error::Error for CheckError {}

pub struct ContaminationCheck(ContaminationRequest);

impl ContaminationCheck {
    /// Use the admitted training manifest. Keep the evaluator's receipt
    /// outside these bytes so it cannot change the manifest identity.
    pub fn new(
        train: ObjectId,
        manifest: &DataManifest,
        scope: QueryScope,
        limit: usize,
        depth: usize,
    ) -> Result<Self, CheckError> {
        let bytes = manifest
            .encode(limit, depth)
            .map_err(|_| CheckError::Scope)?;
        if ObjectType::BLOB.id_of(&bytes) != train {
            return Err(CheckError::Scope);
        }
        let request = ContaminationRequest {
            train_manifest: *train.as_bytes(),
            eval_set_refs: scope.eval_set_refs,
            normalization: manifest.normalization,
            records: scope.records,
            eligible_starts: scope.eligible_starts,
            query: scope.query,
        };
        request
            .encode(limit, depth)
            .map_err(|_| CheckError::Scope)?;
        Ok(Self(request))
    }

    pub fn request_contamination_check(
        &self,
        evaluator: &mut impl Evaluator,
    ) -> Result<EvalReceiptRef, CheckError> {
        if !evaluator.authorized(&self.0) {
            return Err(CheckError::Permission);
        }
        let receipt = evaluator.request(&self.0).ok_or(CheckError::Unknown)?;
        self.recheck(
            evaluator,
            ObjectId::from_bytes(self.0.train_manifest),
            &receipt,
        )?;
        Ok(receipt)
    }

    /// Recheck the two independent intent entries without repeating a query.
    pub fn recheck(
        &self,
        evaluator: &mut impl Evaluator,
        train: ObjectId,
        receipt: &EvalReceiptRef,
    ) -> Result<(), CheckError> {
        if train.as_bytes() != &self.0.train_manifest {
            return Err(CheckError::Scope);
        }
        if !evaluator.authorized(&self.0) {
            return Err(CheckError::Permission);
        }
        if !evaluator.verify(&self.0, receipt) {
            return Err(CheckError::Unknown);
        }
        Ok(())
    }
}
