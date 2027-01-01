use mf_types::Reason;
use mf_types::records::*;

const LIMIT: usize = 4096;
fn read(bytes: &[u8]) -> Result<Record, Reason> {
    Record::decode(bytes, LIMIT, 32)
}

#[test]
fn cursor_bytes_and_wrong_frames() {
    let typed = ViewCursor {
        project: 1,
        incarnation: 2,
        after_seq: 3,
    };
    let mut bytes = Vec::from(4u64.to_le_bytes());
    bytes.extend(12u64.to_le_bytes());
    bytes.extend(b"ViewCursor@1");
    for n in 1..=3u64 {
        bytes.extend(8u64.to_le_bytes());
        bytes.extend(n.to_le_bytes());
    }
    assert_eq!(typed.encode(LIMIT, 1).unwrap(), bytes);
    assert_eq!(read(&bytes).unwrap(), Record::from(typed.clone()));
    for i in 0..bytes.len() {
        assert!(read(&bytes[..i]).is_err());
    }
    let mut bad = bytes.clone();
    bad.push(0);
    assert!(read(&bad).is_err());
    for count in [0u64, 3, 5, u64::MAX] {
        bad = bytes.clone();
        bad[..8].copy_from_slice(&count.to_le_bytes());
        assert!(read(&bad).is_err());
    }
    bad = bytes.clone();
    bad[27] = b'2';
    assert_eq!(read(&bad), Err(Reason::Version));
    bad[8..16].fill(255);
    assert!(read(&bad).is_err());
    assert_eq!(typed.encode(bytes.len() - 1, 32), Err(Reason::Size));
    assert_eq!(
        Record::decode(&bytes, bytes.len() - 1, 32),
        Err(Reason::Size)
    );
    assert_eq!(Record::decode(&bytes, LIMIT, 0), Err(Reason::Depth));
}

#[test]
fn sums_sets_and_shapes() {
    let record = ImportResult {
        actual_toolchain: [7; 32],
        outcome: ImportOutcome::ClaimOnly([3; 32]),
    };
    let mut bytes = record.encode(LIMIT, 32).unwrap();
    assert_eq!(read(&bytes).unwrap(), Record::from(record.clone()));
    let tag = 16 + "ImportResult@1".len() + 8;
    assert_eq!(&bytes[tag..tag + 4], &2u32.to_le_bytes());
    assert_eq!(record.encode(LIMIT, 1), Err(Reason::Depth));
    assert_eq!(Record::decode(&bytes, LIMIT, 1), Err(Reason::Depth));
    bytes[tag] = 99;
    assert_eq!(read(&bytes), Err(Reason::UnknownEnum));
    bytes[tag] = 2;
    bytes[tag + 4] = 0;
    assert!(read(&bytes).is_err());
    let codec = |c| Codec {
        name: "A".into(),
        schema: [c; 32],
    };
    let offer = |v| WorkerAgreement { agreed: Set(v) };
    for second in [1, 2] {
        assert!(
            offer(vec![codec(2), codec(second)])
                .encode(LIMIT, 32)
                .is_err()
        );
    }
    let mut sorted = offer(vec![codec(1), codec(2)]).encode(LIMIT, 32).unwrap();
    assert!(read(&sorted).is_ok());
    let n = sorted.len();
    sorted[n - 32..].fill(1);
    assert!(read(&sorted).is_err());
    sorted[n - 32..].fill(0);
    assert!(read(&sorted).is_err());
    let start = 16 + "WorkerAgreement@1".len() + 8;
    sorted[start..start + 8].fill(255);
    assert!(read(&sorted).is_err());
}

#[test]
fn cuts_are_local_and_contiguous() {
    let mut cuts = CutManifest {
        policy: PolicyBinding {
            id: "p".into(),
            version: 1,
            hash: [0; 32],
        },
        run: [1; 32],
        attempt: 1,
        output: "o".into(),
        ranges: vec![],
    };
    assert!(cuts.encode(LIMIT, 32).is_ok());
    cuts.ranges = vec![RowRange { start: 0, end: 3 }, RowRange { start: 3, end: 4 }];
    let mut bytes = cuts.encode(LIMIT, 32).unwrap();
    assert_eq!(read(&bytes).unwrap(), Record::from(cuts.clone()));
    let n = bytes.len();
    for start in [2, 4, 5] {
        cuts.ranges[1].start = start;
        assert!(cuts.encode(LIMIT, 32).is_err());
        bytes[n - 24] = start as u8;
        assert!(read(&bytes).is_err());
    }
}

#[test]
fn schedule_and_program_identities_have_distinct_inputs() {
    let arithmetic = Arithmetic {
        domain: [0; 32],
        inputs: vec![],
        results: vec![],
        instructions: vec![],
        selection_rule: [1; 32],
        fault_order: [2; 32],
        effect_order: [3; 32],
        commit_order: [4; 32],
        stop_order: [5; 32],
        implementation_modes: vec![],
        options: [6; 32],
    };
    let schedule = arithmetic.schedule_id(LIMIT, 32).unwrap();
    let mut program = Program {
        schedule_id: schedule,
        arithmetic,
        placement: Placement {
            buffers: vec![],
            transfers: vec![],
            fences: vec![],
            tasks: vec![],
            target: [7; 32],
            support: vec![],
            providers: vec![],
        },
        maps: ProgramMaps {
            source_closure: NonEmpty(vec![[8; 32]]),
            entry: [9; 32],
            variant: [10; 32],
            observer: [11; 32],
            sites: vec![],
            cuts: vec![],
            live_maps: vec![],
            transfer_maps: vec![],
            invariants: vec![],
            premises: vec![],
            measures: vec![],
            construction_rules: vec![],
        },
    };
    let id = program.program_id(LIMIT, 32).unwrap();
    program.maps.entry[0] ^= 1;
    assert_ne!(program.program_id(LIMIT, 32).unwrap(), id);
    program.maps.entry[0] ^= 1;
    program.placement.target[0] ^= 1;
    assert_ne!(program.program_id(LIMIT, 32).unwrap(), id);
    assert_eq!(program.arithmetic.schedule_id(LIMIT, 32).unwrap(), schedule);
    program.arithmetic.options[0] ^= 1;
    assert_ne!(program.arithmetic.schedule_id(LIMIT, 32).unwrap(), schedule);
    assert_eq!(program.program_id(LIMIT, 32), Err(Reason::Digest));
}

#[test]
fn import_reports_the_actual_toolchain_even_on_denial() {
    let result = ImportResult {
        actual_toolchain: [5; 32],
        outcome: ImportOutcome::Denied(Box::new(ImportReason {
            kind: "Toolchain".into(),
            detail: "Package version differs".into(),
        })),
    };
    let mut bytes = result.encode(LIMIT, 32).unwrap();
    assert_eq!(ImportResult::decode(&bytes, LIMIT, 32).unwrap(), result);
    assert!(bytes.ends_with(&[5; 32]));
    bytes.truncate(bytes.len() - 40);
    bytes[0] = 2;
    assert_eq!(read(&bytes), Err(Reason::Count));
}
