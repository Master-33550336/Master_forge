use super::{ObjectId, ObjectType};
use mf_types::records::{
    ObservedRead, Query, ReadCoverage, ReadDeclaration, ReadHandle, ReadSelector,
};
use std::collections::BTreeSet;

type QueryKey<'a> = (
    &'a str,
    &'a [u8; 32],
    &'a [u8; 32],
    &'a [u8; 32],
    &'a [u8; 32],
);
fn query_key(q: &Query) -> QueryKey<'_> {
    (&q.kind, &q.predicate, &q.exclusions, &q.ordering, &q.ties)
}

/// Compare the actual reads with the reviewed declaration. A matching log
/// alone cannot establish coverage. Preserve repeats, absence and empty lists.
pub(super) fn read_binding(
    declaration: &ReadDeclaration,
    handle: &ReadHandle,
    bytes: usize,
    depth: usize,
) -> Result<ObjectId, &'static str> {
    if declaration.coverage == ReadCoverage::Unknown {
        return Err("Read coverage is unknown. Recompute from an authorized view.");
    }
    let encoded = declaration
        .encode(bytes, depth)
        .map_err(|_| "Check the read declaration and its encoding budget.")?;
    if ObjectType::BLOB.id_of(&encoded).as_bytes() != &handle.declaration {
        return Err("The read log names another declaration. Recompute the result.");
    }
    let log = handle
        .encode(bytes - encoded.len(), depth)
        .map_err(|_| "Check the read log and its encoding budget.")?;
    let mut lookups = BTreeSet::new();
    let mut queries = BTreeSet::new();
    for selector in &declaration.allowed.0 {
        match selector {
            ReadSelector::Lookup(l) => {
                lookups.insert((l.kind.as_str(), l.key.as_ref()));
            }
            ReadSelector::Query(q) => {
                queries.insert(query_key(q));
            }
        }
    }
    for read in &handle.actual {
        let (visibility, allowed) = match read {
            ObservedRead::Lookup(l) => (
                l.visibility,
                lookups.contains(&(l.selector.kind.as_str(), l.selector.key.as_ref())),
            ),
            ObservedRead::Query(q) => (q.visibility, queries.contains(&query_key(&q.selector))),
        };
        if !allowed || visibility != declaration.visibility {
            return Err("A read fell outside the declaration. Check the selector and visibility.");
        }
    }
    Ok(ObjectType::BLOB.id_of(&log))
}
