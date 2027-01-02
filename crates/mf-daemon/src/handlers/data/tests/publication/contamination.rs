//! Only public references cross this boundary. The fixture never evaluates a query.
use super::example;
use crate::handlers::data::{ContaminationCheck, Evaluator, QueryScope};
use mf_types::{
    ObjectId, ObjectType,
    records::{ContaminationRequest, EvalReceiptRef, NonEmpty},
};

fn scope() -> QueryScope {
    QueryScope {
        eval_set_refs: NonEmpty(vec![[1; 32], [2; 32]]),
        records: [3; 32],
        eligible_starts: [4; 32],
        query: [5; 32],
    }
}

struct Fixture {
    approved: ContaminationRequest,
    receipt: EvalReceiptRef,
    current: bool,
    confirmed: bool,
    requests: usize,
}
impl Evaluator for Fixture {
    fn authorized(&mut self, request: &ContaminationRequest) -> bool {
        self.current && request == &self.approved
    }
    fn request(&mut self, request: &ContaminationRequest) -> Option<EvalReceiptRef> {
        assert_eq!(request, &self.approved);
        self.requests += 1;
        Some(self.receipt.clone())
    }
    fn verify(&mut self, request: &ContaminationRequest, receipt: &EvalReceiptRef) -> bool {
        self.confirmed && request == &self.approved && receipt == &self.receipt
    }
}

#[test]
fn request_and_reuse_check_the_full_scope_without_another_query() {
    let (_, manifest) = example();
    let original = manifest.encode(8192, 16).unwrap();
    let train = ObjectType::BLOB.id_of(&original);
    let check = ContaminationCheck::new(train, &manifest, scope(), 8192, 16).unwrap();
    let mut evaluator = Fixture {
        approved: ContaminationRequest {
            train_manifest: *train.as_bytes(),
            eval_set_refs: scope().eval_set_refs,
            normalization: manifest.normalization,
            records: [3; 32],
            eligible_starts: [4; 32],
            query: [5; 32],
        },
        receipt: EvalReceiptRef {
            receipt_id: [6; 32],
            eval_set_ref: [1; 32],
            verdict: [7; 32],
            issued_by: [8; 32],
        },
        current: false,
        confirmed: true,
        requests: 0,
    };
    assert!(check.request_contamination_check(&mut evaluator).is_err());
    assert_eq!(evaluator.requests, 0);
    evaluator.current = true;
    let receipt = check.request_contamination_check(&mut evaluator).unwrap();
    assert!(check.recheck(&mut evaluator, train, &receipt).is_ok());
    assert!(
        check
            .recheck(&mut evaluator, ObjectId::from_bytes([9; 32]), &receipt)
            .is_err()
    );
    for field in 0..4 {
        let mut altered = receipt.clone();
        match field {
            0 => altered.receipt_id[0] ^= 1,
            1 => altered.eval_set_ref[0] ^= 1,
            2 => altered.verdict[0] ^= 1,
            _ => altered.issued_by[0] ^= 1,
        }
        assert!(check.recheck(&mut evaluator, train, &altered).is_err());
    }
    let original_scope = evaluator.approved.clone();
    for field in 0..6 {
        let a = &mut evaluator.approved;
        match field {
            0 => a.train_manifest[0] ^= 1,
            1 => a.eval_set_refs.0.reverse(),
            2 => a.normalization[0] ^= 1,
            3 => a.records[0] ^= 1,
            4 => a.eligible_starts[0] ^= 1,
            _ => a.query[0] ^= 1,
        }
        assert!(check.recheck(&mut evaluator, train, &receipt).is_err());
        evaluator.approved = original_scope.clone();
    }
    evaluator.current = false;
    assert!(check.recheck(&mut evaluator, train, &receipt).is_err());
    evaluator.current = true;
    evaluator.confirmed = false;
    assert!(check.recheck(&mut evaluator, train, &receipt).is_err());
    assert_eq!(evaluator.requests, 1);
    assert_eq!(manifest.encode(8192, 16).unwrap(), original);
    let mut empty = scope();
    empty.eval_set_refs.0.clear();
    assert!(ContaminationCheck::new(train, &manifest, empty, 8192, 16).is_err());
    let mut different = manifest;
    different.normalization[0] ^= 1;
    assert!(ContaminationCheck::new(train, &different, scope(), 8192, 16).is_err());
}
