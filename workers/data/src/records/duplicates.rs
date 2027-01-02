//! One normalized schema per comparison. Keep the supplied occurrence order.
//! Only indices into the borrowed bytes are sorted.
use super::{Error, duplicate_key};
use mf_types::records::{Dedup, DedupParams, DedupStats, DuplicateKeys};
use mf_types::{ObjectType, Reason};

pub struct DuplicateEvidence {
    pub parameters: DedupParams,
    pub keys: DuplicateKeys,
    pub statistics: DedupStats,
}

impl DuplicateEvidence {
    pub fn references(&self, limit: usize, depth: usize) -> Result<Dedup, Reason> {
        let id = |bytes: Vec<u8>| *ObjectType::BLOB.id_of(&bytes).as_bytes();
        Ok(Dedup {
            parameters: id(self.parameters.encode(limit, depth)?),
            normalized_keys: id(self.keys.encode(limit, depth)?),
            statistics: id(self.statistics.encode(limit, depth)?),
        })
    }
}

/// Accept only the normalized rows of one frozen recipe, including repeats.
/// For numeric rows use the complete normalized tuple, even on token shards.
pub fn exact_duplicates(
    parameters: DedupParams,
    rows: &[&[u8]],
    limit: usize,
) -> Result<DuplicateEvidence, Error> {
    collect(parameters, rows, limit, duplicate_key)
}

fn collect(
    parameters: DedupParams,
    rows: &[&[u8]],
    limit: usize,
    key: impl Fn(&[u8]) -> [u8; 32],
) -> Result<DuplicateEvidence, Error> {
    if rows.len() > limit / (size_of::<usize>() + size_of::<[u8; 32]>()) {
        return Err(Error::Limit);
    }
    let mut keys = Vec::new();
    let mut order = Vec::new();
    keys.try_reserve_exact(rows.len())
        .map_err(|_| Error::Limit)?;
    order
        .try_reserve_exact(rows.len())
        .map_err(|_| Error::Limit)?;
    keys.extend(rows.iter().map(|row| key(row)));
    order.extend(0..rows.len());
    order.sort_unstable_by(|&a, &b| keys[a].cmp(&keys[b]).then_with(|| rows[a].cmp(rows[b])));
    order.dedup_by(|a, b| keys[*a] == keys[*b] && rows[*a] == rows[*b]);
    let accepted = rows.len() as u64;
    let unique = order.len() as u64;
    Ok(DuplicateEvidence {
        parameters,
        keys: DuplicateKeys { keys },
        statistics: DedupStats {
            accepted,
            unique,
            repeats: accepted - unique,
        },
    })
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keep_each_occurrence_and_check_bytes_on_a_key_match() {
        let rows: &[&[u8]] = &[b"red", b"", b"red", b"blue", b"", b"Red"];
        let params = DedupParams {
            normalization: [2; 32],
            ordered_schema: [1; 32],
        };
        let evidence = exact_duplicates(params.clone(), rows, 4096).unwrap();
        assert_eq!(evidence.parameters, params);
        assert_eq!(
            evidence.keys.keys,
            rows.iter().map(|b| duplicate_key(b)).collect::<Vec<_>>()
        );
        assert_eq!(
            evidence.statistics,
            DedupStats {
                accepted: 6,
                unique: 4,
                repeats: 2
            }
        );
        let refs = evidence.references(4096, 16).unwrap();
        assert_eq!(
            refs.normalized_keys,
            *ObjectType::BLOB
                .id_of(&evidence.keys.encode(4096, 16).unwrap())
                .as_bytes()
        );
        assert!(evidence.references(1, 16).is_err());
        let same_key = collect(params.clone(), rows, 4096, |_| [0; 32]).unwrap();
        assert_eq!(same_key.keys.keys, [[0; 32]; 6]);
        assert_eq!(same_key.statistics, evidence.statistics);
        let bound = rows.len() * (size_of::<usize>() + size_of::<[u8; 32]>());
        assert!(exact_duplicates(params.clone(), rows, bound - 1).is_err());
        assert!(exact_duplicates(params, rows, bound).is_ok());
    }
}
