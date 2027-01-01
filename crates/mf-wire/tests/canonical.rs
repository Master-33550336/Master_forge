use mf_types::{
    Reason, RequestId,
    records::{Codec as Binding, Record, Set, ViewCursor, WorkerOffer},
};
use mf_wire::{ALL, CONTRACTS, Codec, Frame, JOBS, MAX_BYTES, MAX_DEPTH, Message};

fn frame(bytes: Vec<u8>) -> Frame {
    Frame {
        request: RequestId::from_raw(1),
        body: Message::Canonical(bytes),
    }
}

#[test]
fn canonical_frames_need_the_feature_and_strict_content() {
    let c = Codec::new(MAX_BYTES, MAX_DEPTH, ALL).unwrap();
    let old = Codec::new(MAX_BYTES, MAX_DEPTH, &[JOBS]).unwrap();
    let b = ViewCursor {
        project: 1,
        incarnation: 2,
        after_seq: 0,
    }
    .encode(512, 4)
    .unwrap();
    let f = frame(b.clone());
    assert_eq!(old.encode(f.clone()), Err(Reason::Required));
    let mut bytes = c.encode(f.clone()).unwrap();
    assert_eq!(c.decode(&bytes), Ok(f));
    assert_eq!(old.decode(&bytes), Err(Reason::Required));
    let n = bytes.len() - b.len();
    bytes[n] = 7;
    assert!(c.decode(&bytes).is_err());
    assert!(c.encode(frame(vec![])).is_err());
}

#[test]
fn worker_agreement_is_exact() {
    let mut c = Codec::new(MAX_BYTES, MAX_DEPTH, &[CONTRACTS, JOBS]).unwrap();
    let binding = Binding {
        name: "ViewCursor@1".into(),
        schema: Record::schema("ViewCursor@1").unwrap(),
    };
    let mut offer = WorkerOffer {
        offered: Set(vec![binding.clone()]),
        required: Set(vec![binding]),
    };
    let agreed = c.worker_agreement(&offer).unwrap();
    let mut bad = agreed.clone();
    bad.agreed.0.clear();
    assert!(c.bind_worker(&offer, &bad).is_err());
    c.bind_worker(&offer, &agreed).unwrap();
    let b = ViewCursor {
        project: 1,
        incarnation: 1,
        after_seq: 0,
    }
    .encode(256, 4)
    .unwrap();
    assert!(c.encode(frame(b)).is_ok());
    let b = mf_types::records::Loss {
        capture: [0; 32],
        target_views: mf_types::records::NonEmpty(vec![mf_types::records::PredictionValue {
            type_id: [0; 32],
            shape: vec![],
            words: Box::from([]),
        }]),
    }
    .encode(512, 10)
    .unwrap();
    assert_eq!(c.encode(frame(b)), Err(Reason::Required));
    let mut stale = offer.clone();
    stale.offered.0[0].schema[0] ^= 1;
    stale.required = stale.offered.clone();
    assert_eq!(c.worker_agreement(&stale), Err(Reason::Required));
    offer.offered.0.clear();
    assert!(c.worker_agreement(&offer).is_err());
    assert!(
        Codec::new(512, 4, &[CONTRACTS])
            .unwrap()
            .worker_agreement(&offer)
            .is_err()
    );
}

#[test]
fn worker_only_records_require_a_session_and_fresh_agreement() {
    use mf_types::records::WorkerAgreement;
    let mut c = Codec::new(MAX_BYTES, MAX_DEPTH, ALL).unwrap();
    let msg = mf_types::records::JudgeRequest {
        challenge: [1; 32],
        solution: [2; 32],
        configuration: [3; 32],
        budget: [4; 32],
    };
    let request = frame(msg.encode(512, 8).unwrap());
    assert_eq!(c.encode(request.clone()), Err(Reason::Required));
    let binding = Binding {
        name: "JudgeRequest@1".into(),
        schema: mf_types::records::JudgeRequest::SCHEMA,
    };
    let offer = WorkerOffer {
        offered: Set(vec![binding.clone()]),
        required: Set(vec![]),
    };
    let agreed = WorkerAgreement {
        agreed: Set(vec![binding]),
    };
    let handshake = frame(offer.encode(512, 8).unwrap());
    let encoded = c.encode(handshake.clone()).unwrap();
    assert_eq!(c.decode(&encoded), Ok(handshake));
    let response = frame(agreed.encode(512, 8).unwrap());
    assert!(c.encode(response.clone()).is_ok());
    c.bind_worker(&offer, &agreed).unwrap();
    let encoded = c.encode(request.clone()).unwrap();
    assert_eq!(c.decode(&encoded), Ok(request));
    assert_eq!(c.bind_worker(&offer, &agreed), Err(Reason::Duplicate));
    assert_eq!(c.encode(response), Err(Reason::Duplicate));
    let fresh = Codec::new(MAX_BYTES, MAX_DEPTH, ALL).unwrap();
    assert_eq!(fresh.decode(&encoded), Err(Reason::Required));
}
