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

fn binding(name: &str) -> Binding {
    let name = format!("{name}@1");
    Binding {
        schema: Record::schema(&name).unwrap(),
        name,
    }
}

#[test]
fn worker_requests_and_replies_require_fresh_agreement_in_both_directions() {
    let vectors = include_str!("../../../schemas/contracts/vectors/positive.jsonl");
    for name in [
        "WorkerEffect",
        "WorkerContinuation",
        "ReferenceRequest",
        "ReferenceCapture",
        "Predict",
        "Loss",
        "JudgeRequest",
        "JudgeResult",
        "QueryRegion",
        "RegionSupport",
        "ImportRequest",
        "ImportResult",
    ] {
        let key = format!(r#""record":"{name}""#);
        let row = vectors.lines().rfind(|line| line.contains(&key)).unwrap();
        let hex = row
            .rsplit_once(r#","hex":""#)
            .unwrap()
            .1
            .split_once('"')
            .unwrap()
            .0;
        let msg = frame(
            (0..hex.len())
                .step_by(2)
                .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
                .collect(),
        );
        let offer = WorkerOffer {
            offered: Set(vec![binding(name)]),
            required: Set(vec![]),
        };
        let session = || Codec::new(MAX_BYTES, MAX_DEPTH, ALL).unwrap();
        let mut c = session();
        let reply = c.worker_agreement(&offer).unwrap();
        c.bind_worker(&offer, &reply).unwrap();
        let encoded = c.encode(msg.clone()).unwrap();
        assert_eq!(c.decode(&encoded), Ok(msg.clone()), "{name}");
        let mut peer = session();
        assert_eq!(peer.encode(msg.clone()), Err(Reason::Required), "{name}");
        assert_eq!(peer.decode(&encoded), Err(Reason::Required), "{name}");
        peer.bind_worker(&offer, &reply).unwrap();
        assert_eq!(peer.decode(&encoded), Ok(msg.clone()), "{name}");
        let fresh = session();
        assert_eq!(fresh.decode(&encoded), Err(Reason::Required), "{name}");
        assert_eq!(fresh.encode(msg), Err(Reason::Required), "{name}");
    }
}

#[test]
fn peer_can_decline_optional_codecs_but_cannot_add_or_drop_requirements() {
    use mf_types::records::WorkerAgreement;
    let mut c = Codec::new(MAX_BYTES, MAX_DEPTH, ALL).unwrap();
    let mut offer = WorkerOffer {
        offered: Set(vec![binding("Loss"), binding("ViewCursor")]),
        required: Set(vec![binding("Loss")]),
    };
    let reply = |v| WorkerAgreement { agreed: Set(v) };
    let mut stale = binding("Loss");
    stale.schema[0] ^= 1;
    for bad in [
        vec![],
        vec![binding("ViewCursor")],
        vec![stale],
        vec![binding("Loss"), binding("Predict")],
        vec![binding("Loss"), binding("Loss")],
        vec![binding("ViewCursor"), binding("Loss")],
    ] {
        assert!(c.bind_worker(&offer, &reply(bad)).is_err());
    }
    c.bind_worker(&offer, &reply(vec![binding("Loss")]))
        .unwrap();
    let mut peer = Codec::new(MAX_BYTES, MAX_DEPTH, ALL).unwrap();
    offer.required.0.clear();
    peer.bind_worker(&offer, &reply(vec![])).unwrap();
    let cursor = ViewCursor {
        project: 1,
        incarnation: 2,
        after_seq: 0,
    };
    let msg = frame(cursor.encode(512, 4).unwrap());
    assert_eq!(c.encode(msg.clone()), Err(Reason::Required));
    assert_eq!(peer.encode(msg), Err(Reason::Required));
}
