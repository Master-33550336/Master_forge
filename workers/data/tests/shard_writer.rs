use mf_data::shards::write_parquet;
use mf_types::ObjectType;
use parquet::{
    basic::{Compression, Encoding, Repetition, Type},
    file::reader::{FileReader, SerializedFileReader},
    record::RowAccessor,
};

#[test]
fn same_fragments_same_file_and_identity() {
    let rows: &[&[u8]] = &[b"abc", b"", b"\xce", b"\xbb", b"\0\xff", b"abc"];
    let file = write_parquet(rows, 1 << 20).unwrap();
    let expected = [
        0x50, 0x41, 0x52, 0x31, 0x15, 0x00, 0x15, 0x44, 0x15, 0x44, 0x2c, 0x15, 0x0c, 0x15, 0x00,
        0x15, 0x06, 0x15, 0x06, 0x00, 0x00, 0x03, 0x00, 0x00, 0x00, 0x61, 0x62, 0x63, 0x00, 0x00,
        0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0xce, 0x01, 0x00, 0x00, 0x00, 0xbb, 0x02, 0x00, 0x00,
        0x00, 0x00, 0xff, 0x03, 0x00, 0x00, 0x00, 0x61, 0x62, 0x63, 0x15, 0x02, 0x19, 0x2c, 0x48,
        0x06, 0x73, 0x63, 0x68, 0x65, 0x6d, 0x61, 0x15, 0x02, 0x00, 0x15, 0x0c, 0x25, 0x00, 0x18,
        0x08, 0x66, 0x72, 0x61, 0x67, 0x6d, 0x65, 0x6e, 0x74, 0x00, 0x16, 0x0c, 0x19, 0x1c, 0x19,
        0x1c, 0x26, 0x00, 0x1c, 0x15, 0x0c, 0x19, 0x25, 0x00, 0x06, 0x19, 0x18, 0x08, 0x66, 0x72,
        0x61, 0x67, 0x6d, 0x65, 0x6e, 0x74, 0x15, 0x00, 0x16, 0x0c, 0x16, 0x66, 0x16, 0x66, 0x26,
        0x08, 0x49, 0x1c, 0x15, 0x00, 0x15, 0x00, 0x15, 0x02, 0x00, 0x00, 0x00, 0x16, 0x66, 0x16,
        0x0c, 0x26, 0x08, 0x16, 0x66, 0x14, 0x00, 0x00, 0x28, 0x10, 0x50, 0x61, 0x72, 0x71, 0x75,
        0x65, 0x74, 0x50, 0x72, 0x6f, 0x66, 0x69, 0x6c, 0x65, 0x40, 0x31, 0x19, 0x1c, 0x1c, 0x00,
        0x00, 0x00, 0x70, 0x00, 0x00, 0x00, 0x50, 0x41, 0x52, 0x31,
    ];
    assert_eq!(file, expected);
    let repeated = write_parquet(rows, file.len()).unwrap();
    assert_eq!(file, repeated);
    assert_eq!(
        ObjectType::BLOB.id_of(&file),
        ObjectType::BLOB.id_of(&repeated)
    );
    assert!(write_parquet(rows, file.len() - 1).is_err());
    assert!(write_parquet(rows, 0).is_err());

    let reader = SerializedFileReader::new(bytes::Bytes::from(file)).unwrap();
    let meta = reader.metadata().file_metadata();
    assert!(meta.key_value_metadata().is_none());
    assert_eq!(meta.created_by(), Some("ParquetProfile@1"));
    assert_eq!(meta.version(), 1);
    assert_eq!(meta.num_rows(), rows.len() as i64);
    let schema = meta.schema_descr();
    assert_eq!(schema.num_columns(), 1);
    assert_eq!(schema.root_schema().name(), "schema");
    let field = schema.column(0);
    assert_eq!(field.physical_type(), Type::BYTE_ARRAY);
    assert_eq!(field.name(), "fragment");
    assert!(field.logical_type_ref().is_none());
    assert_eq!(
        field.self_type().get_basic_info().repetition(),
        Repetition::REQUIRED
    );
    for group in reader.metadata().row_groups() {
        let col = group.column(0);
        assert_eq!(col.compression(), Compression::UNCOMPRESSED);
        assert!(col.dictionary_page_offset().is_none());
        assert!(col.statistics().is_none());
        assert!(col.column_index_offset().is_none());
        assert!(col.offset_index_offset().is_none());
        assert!(col.bloom_filter_offset().is_none());
        assert!(col.encodings().any(|e| e == Encoding::PLAIN));
    }
    let found = reader
        .get_row_iter(None)
        .unwrap()
        .map(|r| r.unwrap().get_bytes(0).unwrap().data().to_vec())
        .collect::<Vec<_>>();
    assert_eq!(found, rows);
}

#[test]
fn group_boundary_counts_empty_fragments() {
    for n in [65535, 65536, 65537] {
        let rows = vec![b"".as_slice(); n];
        let file = write_parquet(&rows, 1 << 20).unwrap();
        assert_eq!(file, write_parquet(&rows, file.len()).unwrap());
        let reader = SerializedFileReader::new(bytes::Bytes::from(file)).unwrap();
        assert_eq!(reader.num_row_groups(), n.div_ceil(65536));
        assert_eq!(
            reader.metadata().row_group(0).num_rows(),
            n.min(65536) as i64
        );
        if n > 65536 {
            assert_eq!(reader.metadata().row_group(1).num_rows(), 1);
        }
    }
}

#[test]
fn pinned_file_is_identical_across_time_zones() {
    // Separate processes keep the time zone of other tests untouched.
    // Both writes must match the entire same pinned byte array.
    for zone in ["UTC", "Asia/Kolkata"] {
        let run = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "same_fragments_same_file_and_identity"])
            .env("TZ", zone)
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&run.stdout);
        assert!(
            run.status.success() && stdout.contains("test result: ok. 1 passed;"),
            "{zone}: {stdout} {}",
            String::from_utf8_lossy(&run.stderr)
        );
    }
}
