//! Run the independent shard plans through the trusted reader.
use super::*;
use crate::shards::{Accepted, write_shards};
use mf_types::records::{
    ComponentPopulation, DataManifest, ManifestSpec, NonEmpty, Occurrence, OpenStream,
    OrderedSchema, PopulationEntry, Representation,
};
use std::{collections::BTreeMap, ops::Range};

#[derive(Default)]
struct Files(BTreeMap<ObjectId, Vec<u8>>);
impl StreamAccess for Files {
    fn authorize(&mut self, _: &OpenStream) -> Result<()> {
        Ok(())
    }
    fn verified_len(&mut self, key: ObjectId) -> Result<usize> {
        Ok(self.0[&key].len())
    }
    fn read_verified(&mut self, key: ObjectId, range: Range<usize>) -> Result<Vec<u8>> {
        assert!(range.len() <= mf_wire::MAX_PART_BYTES);
        Ok(self.0[&key][range].to_vec())
    }
}

enum Check {
    Read,
    WrongLength,
    EmptyEnd,
    Metadata,
}

fn run(x: &Value, check: Check) {
    let wrong_length = matches!(check, Check::WrongLength);
    let spec = ManifestSpec::decode(&bytes(&x["spec_hex"]), LIMIT, DEPTH).unwrap();
    let width = match spec.shard_plan.representation {
        Representation::U16 => 2,
        Representation::U32 => 4,
        Representation::Parquet => 1,
    };
    let schema = OrderedSchema::decode(&bytes(&x["ordered_schema_hex"]), LIMIT, DEPTH).unwrap();
    let mut manifest = DataManifest::decode(&bytes(&x["manifest_hex"]), LIMIT, DEPTH).unwrap();
    let rows = x["rows"].as_array().unwrap();
    let mut next = 0u8..;
    let data = rows
        .iter()
        .map(|r| {
            next.by_ref()
                .take(num(&r["length"]) as usize * width)
                .collect::<Vec<_>>()
        })
        .collect::<Vec<_>>();
    let records = rows
        .iter()
        .zip(&data)
        .map(|(r, payload)| {
            let o = &r["occurrence"];
            Accepted {
                occurrence: Occurrence {
                    revision: *id(&o["revision"]).as_bytes(),
                    split: o["split"].as_str().unwrap().into(),
                    ordinal: num(&o["ordinal"]),
                },
                raw: num(&r["raw_start"])..num(&r["raw_end"]),
                payload,
            }
        })
        .collect::<Vec<_>>();
    let mut files = Files::default();
    let mut shards = manifest.shards.iter_mut();
    write_shards(
        &spec.shard_plan,
        &schema.kind,
        &records,
        LIMIT,
        |shard, file| {
            let expected = shards.next().unwrap();
            expected.content = shard.content;
            assert_eq!(expected, &shard);
            files.0.insert(ObjectId::from_bytes(shard.content), file);
            Ok(())
        },
    )
    .unwrap();
    assert!(shards.next().is_none());
    if wrong_length {
        let shard = &mut manifest.shards[0];
        let file = if width == 1 {
            let mut fragments = shard
                .spans
                .iter()
                .map(|s| vec![0; s.length as usize])
                .collect::<Vec<_>>();
            fragments[0].push(0);
            crate::shards::write_parquet(
                &fragments.iter().map(Vec::as_slice).collect::<Vec<_>>(),
                LIMIT,
            )
            .unwrap()
        } else {
            vec![0; shard.elements as usize * width + 1]
        };
        let key = ObjectType::BLOB.id_of(&file);
        shard.content = *key.as_bytes();
        files.0.insert(key, file);
    }
    let measured = records
        .iter()
        .map(|r| AcceptedRow {
            occurrence: &r.occurrence,
            raw_start: r.raw.start,
            raw_end: r.raw.end,
            elements: (r.payload.len() / width) as u64,
        })
        .collect::<Vec<_>>();
    let key = ObjectType::BLOB.id_of(&manifest.encode(LIMIT, DEPTH).unwrap());
    let inventory =
        [ReaderManifest::check(key, &manifest, &spec, &schema, &measured, LIMIT, DEPTH).unwrap()];
    let units = records.len() as u64;
    let inputs = [ComponentPopulation {
        population: records
            .iter()
            .map(|r| PopulationEntry {
                manifest: *key.as_bytes(),
                occurrence: r.occurrence.clone(),
                start: 0,
            })
            .collect(),
        index_table: (0..units).collect(),
    }];
    let encoded = inputs[0].encode(LIMIT, DEPTH).unwrap();
    let program = OrderRecord::Program(OrderProgram {
        manifests: vec![key],
        unit: Unit::WholeRecord,
        reset: Reset::PerUnit,
        permutation: Permutation::Sequential,
        bounds: Bounds {
            max_weight: 1,
            max_units: units,
            max_sort_bytes: 40 * units,
        },
        planned_updates: units,
    });
    let order = program.id(LIMIT).unwrap();
    let segment = OrderRecord::Segment(Segment {
        program: order,
        index: 0,
        predecessor: None,
        plan_revision: 1,
        decision: None,
        branch: 0,
        predecessor_cut: None,
        boundary: 0,
        components: vec![Component {
            identity: encoded.identity(),
            index_table: ObjectType::BLOB.id_of(&encoded.index_table),
            units,
        }],
        stages: vec![Stage {
            start: 0,
            end: units,
            batch: 1,
            weights: vec![1],
        }],
        counters: vec![],
    });
    let initial = vec![segment.id(LIMIT).unwrap()];
    let at = OrderRecord::Cursor(OrderCursor {
        program: order,
        chain: initial.clone(),
        seed: 1,
        boundary: Boundary::Zero,
        k: 0,
        i: 0,
        counters: vec![(0, 0, 0)],
        world: 1,
        carry: None,
    });
    let plan = Plan {
        program,
        curriculum: OrderRecord::Curriculum(Curriculum {
            order,
            segments: initial.clone(),
            rules: vec![],
        }),
        segments: vec![segment],
        order,
        initial,
        approvals: Default::default(),
        alternatives: vec![],
        seed: 1,
        step_order: order,
    };
    let verified = plan
        .verify(&at, 1, Boundary::Zero, ObjectId::from_bytes([0; 32]))
        .unwrap();
    let req = OpenStream {
        manifests: NonEmpty(vec![*key.as_bytes()]),
        sampler: *order.as_bytes(),
        seed: 1,
        cursor: *at.id(LIMIT).unwrap().as_bytes(),
        authority: [3; 16],
    };
    if matches!(check, Check::EmptyEnd) {
        assert_eq!(
            measured.iter().map(|r| r.elements).collect::<Vec<_>>(),
            [2, 0]
        );
        let stream = verified
            .open_stream(&req, &inputs, &inventory, limits(), &mut files)
            .unwrap();
        assert_eq!(stream.exact_end(Some(0), 2, &[2], &[2]), Ok(2));
        return;
    }
    if matches!(check, Check::Metadata) {
        assert_eq!(width, 1);
        assert_eq!(units, 1);
        let mut small = limits();
        small.bytes = size_of::<Batch>() * small.prefetch
            + size_of::<Visit>()
            + data[0].len()
            + files.0[&ObjectId::from_bytes(manifest.shards[0].content)].len()
            + size_of::<::parquet::data_type::ByteArray>();
        let mut stream = verified
            .open_stream(&req, &inputs, &inventory, small, &mut files)
            .unwrap();
        assert!(matches!(stream.deliver(), Err(Error::Limit)));
        assert_eq!(stream.issued_cursor(), at);
        return;
    }
    let mut stream = verified
        .open_stream(&req, &inputs, &inventory, limits(), &mut files)
        .unwrap();
    if wrong_length {
        assert!(stream.deliver().is_err());
        assert_eq!(stream.issued_cursor(), at);
        return;
    }
    for (i, row) in data.iter().enumerate() {
        let batch = stream.deliver().unwrap().unwrap();
        assert_eq!(batch.visits()[0].record, i as u64);
        assert_eq!(&batch.visits()[0].payload, row);
        assert_eq!(batch.tokens(), (row.len() / width) as u64);
    }
    assert!(stream.deliver().unwrap().is_none());
    if width != 1 {
        return;
    }
    let mut small = limits();
    small.bytes = size_of::<Batch>() * small.prefetch
        + size_of::<Visit>()
        + data[0].len()
        + files.0[&ObjectId::from_bytes(manifest.shards[0].content)].len();
    let mut stream = verified
        .open_stream(&req, &inputs, &inventory, small, &mut files)
        .unwrap();
    assert!(matches!(stream.deliver(), Err(Error::Limit)));
    assert_eq!(stream.issued_cursor(), at);
    for file in files.0.values_mut() {
        file[0] ^= 1;
    }
    let mut stream = verified
        .open_stream(&req, &inputs, &inventory, limits(), &mut files)
        .unwrap();
    assert!(stream.deliver().is_err());
    assert_eq!(stream.issued_cursor(), at);
}

#[test]
fn read_normalized_fragments_including_empty_and_split_rows() {
    let mut cases = 0;
    for line in
        include_str!("../../../../../schemas/contracts/vectors/shard-plan-admission.jsonl").lines()
    {
        let row: Value = serde_json::from_str(line).unwrap();
        if row["check"] == "shard_plan" && row["disposition"] == "Accepted" {
            run(&row["inputs"], Check::Read);
            run(&row["inputs"], Check::WrongLength);
            cases += 1;
        }
    }
    assert_eq!(cases, 9);
}

fn example(case: &str) -> Value {
    include_str!("../../../../../schemas/contracts/vectors/shard-plan-admission.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .find(|row| row["case"] == case && row["disposition"] == "Accepted")
        .unwrap()
}

#[test]
fn exact_end_can_advance_over_an_empty_record_to_a_permitted_cut() {
    run(&example("empty_after_full")["inputs"], Check::EmptyEnd);
}

#[test]
fn a_file_and_one_value_leave_no_room_for_parquet_metadata() {
    run(&example("only_empty")["inputs"], Check::Metadata);
}
