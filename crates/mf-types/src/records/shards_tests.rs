use super::*;
use crate::ObjectType;

fn sample(index_table: Vec<u64>) -> ComponentPopulation {
    ComponentPopulation {
        population: (0..257)
            .map(|start| PopulationEntry {
                manifest: [1; 32],
                occurrence: Occurrence {
                    revision: [2; 32],
                    split: "train".into(),
                    ordinal: 7,
                },
                start,
            })
            .collect(),
        index_table,
    }
}

#[test]
fn table_order_is_numeric_and_strict_in_both_directions() {
    let valid = sample(vec![0, 255, 256]);
    let raw = valid.encode(100_000, 4).unwrap();
    assert_eq!(
        ComponentPopulation::decode(&raw.population, &raw.index_table, 100_000, 4),
        Ok(valid)
    );
    for (indices, error) in [
        (vec![0, 257], ShardError::IndexOutsidePopulation),
        (vec![u64::MAX], ShardError::IndexOutsidePopulation),
        (vec![255, 255], ShardError::IndexOutOfOrder),
        (vec![256, 255], ShardError::IndexOutOfOrder),
    ] {
        let bad = sample(indices);
        assert_eq!(bad.encode(100_000, 4), Err(error));
        let table = encode(&bad.index_table, 128, 4).unwrap();
        assert_eq!(
            ComponentPopulation::decode(&raw.population, &table, 100_000, 4),
            Err(error)
        );
    }
}

#[test]
fn both_bare_lists_are_bounded_and_bind_the_identity() {
    let mut value = sample(vec![0]);
    value.population.truncate(1);
    let raw = value.encode(256, 4).unwrap();
    let mut pair = 2u64.to_le_bytes().to_vec();
    for bytes in [&raw.population, &raw.index_table] {
        pair.extend(32u64.to_le_bytes());
        pair.extend(ObjectType::BLOB.id_of(bytes).as_bytes());
    }
    assert_eq!(raw.component, pair);
    assert_eq!(raw.identity(), ObjectType::BLOB.id_of(&pair));
    for (limit, depth, reason) in [
        (raw.population.len() - 1, 4, Reason::Size),
        (256, 2, Reason::Depth),
    ] {
        assert_eq!(value.encode(limit, depth), Err(ShardError::Codec(reason)));
        assert_eq!(
            ComponentPopulation::decode(&raw.population, &raw.index_table, limit, depth),
            Err(ShardError::Codec(reason))
        );
    }
    for bad in [u64::MAX.to_le_bytes().to_vec(), vec![0; 9], vec![0; 7]] {
        assert!(ComponentPopulation::decode(&bad, &raw.index_table, 256, 4).is_err());
        assert!(ComponentPopulation::decode(&raw.population, &bad, 256, 4).is_err());
    }
    value.index_table.clear();
    let subset = value.encode(256, 4).unwrap();
    assert_ne!(subset.identity(), raw.identity());
    value.population.clear();
    let empty = value.encode(256, 4).unwrap();
    assert_ne!(subset.identity(), empty.identity());
    assert_eq!(empty.population, 0u64.to_le_bytes());
    assert_eq!(empty.index_table, empty.population);
}

#[test]
fn table_limit_is_checked_before_parsing() {
    let empty = 0u64.to_le_bytes();
    let too_large = [0u8; 9];
    assert_eq!(
        ComponentPopulation::decode(&empty, &too_large, 8, 4),
        Err(ShardError::Codec(Reason::Size))
    );
    assert_eq!(
        ComponentPopulation::decode(&empty, &empty, 8, 0),
        Err(ShardError::Codec(Reason::Depth))
    );
}
