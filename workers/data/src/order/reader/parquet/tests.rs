use super::*;
use crate::shards::{single_row_groups, write_parquet};
use mf_types::{
    ObjectType,
    records::{Occurrence, RecordSpan, Representation},
};

fn read(file: Vec<u8>, count: usize, free: usize) -> Result<()> {
    let mut out = Vec::with_capacity(count);
    let result = read_into(file, count, free, &mut out);
    if result.is_ok() {
        assert_eq!(out, vec![b'x'; count]);
    } else {
        assert!(out.is_empty());
    }
    result
}

fn read_into(file: Vec<u8>, count: usize, free: usize, out: &mut Vec<u8>) -> Result<()> {
    let shard = Shard {
        content: *ObjectType::BLOB.id_of(&file).as_bytes(),
        representation: Representation::Parquet,
        elements: count as u64,
        spans: (0..count as u64)
            .map(|i| RecordSpan {
                occurrence: Occurrence {
                    revision: [1; 32],
                    split: "train".into(),
                    ordinal: i,
                },
                raw_start: i,
                raw_end: i + 1,
                record_offset: 0,
                shard_offset: i,
                length: 1,
            })
            .collect(),
    };
    copy(file, &shard, 0..count as u64, out, free)
}

#[test]
fn refuse_extra_groups_before_allocating_the_first_value() {
    let rows = vec![b"x".as_slice(); 1024];
    let good = write_parquet(&rows, 1 << 20).unwrap();
    assert_eq!(read(good.clone(), rows.len(), 0), Err(Error::Limit));
    read(good, rows.len(), 1 << 20).unwrap();
    let file = single_row_groups(&rows);
    assert_eq!(
        read(file, rows.len(), 0),
        Err(Error::Invalid("the Parquet row group count"))
    );
}

#[test]
fn refuse_extra_columns_before_allocating_the_first_value() {
    let mut file = write_parquet(&[b"x"], 4096).unwrap();
    // The group list, followed by the column list in the pinned footer.
    let i = file
        .windows(4)
        .position(|w| w == [0x19, 0x1c, 0x19, 0x1c])
        .unwrap();
    file[i + 3] = 0x2c;
    assert_eq!(
        read(file, 1, 0),
        Err(Error::Invalid("the Parquet column count"))
    );
}

#[test]
fn refuse_extra_schema_entries_before_allocating_the_first_value() {
    let mut file = write_parquet(&[b"x"], 4096).unwrap();
    let i = file
        .windows(4)
        .position(|w| w == [0x15, 0x02, 0x19, 0x2c])
        .unwrap();
    file[i + 3] = 0x3c;
    assert!(matches!(read(file, 1, 0), Err(Error::Invalid(_))));
}

#[test]
fn refuse_extra_encodings_before_allocating_the_first_value() {
    let mut file = write_parquet(&[b"x"], 4096).unwrap();
    let i = file
        .windows(4)
        .position(|w| w == [0x19, 0x25, 0, 6])
        .unwrap();
    file[i + 1] = 0x35;
    assert!(matches!(read(file, 1, 0), Err(Error::Invalid(_))));
}

#[test]
fn refuse_extra_page_fields_before_allocating_the_first_value() {
    let mut file = write_parquet(&[b"x"], 4096).unwrap();
    // A statistics field in place of the end of the data page header.
    let i = file
        .windows(6)
        .position(|w| w == [0x15, 6, 0x15, 6, 0, 0])
        .unwrap();
    file[i + 4] = 0x1c;
    assert!(matches!(read(file, 1, 0), Err(Error::Invalid(_))));
}

#[test]
fn a_full_group_and_a_final_short_group_still_read() {
    let rows = vec![b"x".as_slice(); GROUP + 1];
    read(write_parquet(&rows, 1 << 20).unwrap(), rows.len(), 1 << 20).unwrap();
}

#[test]
fn a_short_destination_never_grows_during_a_read() {
    let file = write_parquet(&[b"x"], 4096).unwrap();
    let mut out = Vec::new();
    assert_eq!(read_into(file, 1, 1 << 20, &mut out), Err(Error::Limit));
    assert_eq!(out.capacity(), 0);
}

#[test]
fn check_multiple_pages_and_long_group_lists() {
    let wide = [b'x'; 1024];
    for (count, row) in [(2048, wide.as_slice()), (15 * GROUP, &[][..])] {
        let file = write_parquet(&vec![row; count], 8 << 20).unwrap();
        let tail = FooterTail::try_new(file.last_chunk().unwrap()).unwrap();
        let n = tail.metadata_length();
        let (data, footer) = file.split_at(file.len() - FOOTER_SIZE - n);
        layout::check(data, &footer[..n], count).unwrap();
    }
}
