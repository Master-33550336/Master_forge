//! Phases 1–3. Keep the table borrowed and traverse the digest graph
//! iteratively. A new visit set belongs to each inspection.
use super::wire::{arg, count, field, items, limit_named, next, order, tag};
use super::*;
use std::collections::{BTreeMap, BTreeSet};
pub(super) type Key = (Tag, Digest);
pub(super) type Table<'a> = BTreeMap<Key, &'a [u8]>;

#[derive(Debug)]
pub struct Exchange<'a> {
    pub(super) bytes: Option<&'a [u8]>,
    pub(super) root: Digest,
    pub(super) entries: Table<'a>,
}
impl Exchange<'_> {
    pub fn root(&self) -> &Digest {
        &self.root
    }
    pub fn preimage(&self, kind: Tag, key: Digest) -> Option<&[u8]> {
        self.entries.get(&(kind, key)).copied()
    }
    pub fn encode(&self) -> Vec<u8> {
        let rows = self
            .entries
            .iter()
            .map(|((kind, digest), b)| {
                let mut k = (*kind as u32).to_le_bytes().to_vec();
                k.extend(0u64.to_le_bytes());
                tuple(&[&k, digest, b])
            })
            .collect::<Vec<_>>();
        let table = tuple(&rows.iter().map(Vec::as_slice).collect::<Vec<_>>());
        tuple(&[PROFILE.as_bytes(), schema(), &self.root, &table])
    }
}

pub(super) fn profile(profile: &[u8], id: &[u8]) -> Result<()> {
    if profile != PROFILE.as_bytes() {
        return Err(error("ProfileUnknown", "profile"));
    }
    if id != schema() {
        return Err(error("ProfileUnknown", "schema"));
    }
    Ok(())
}
fn size(n: u64) -> Result<()> {
    if n > limit_named("exchange_bytes") {
        return Err(error("LimitExceeded", "exchange bytes"));
    }
    Ok(())
}
fn envelope(mut bytes: &[u8]) -> Result<()> {
    size(bytes.len() as u64)?;
    let n = count(&mut bytes)?;
    if n > (bytes.len() / 8) as u64 {
        return Err(malformed("short"));
    }
    if n != 4 {
        return Err(malformed("field count"));
    }
    let p = next(&mut bytes)?;
    Value::read("text(text)", p)?;
    let id = next(&mut bytes)?;
    Value::read("digest", id)?;
    profile(p, id)
}
fn digest(bytes: &[u8]) -> Digest {
    bytes.try_into().expect("checked digest")
}
fn record(k: u32) -> Tag {
    match k {
        0 => Tag::Meaning,
        1 => Tag::Parameter,
        2 => Tag::Node,
        3 => Tag::Region,
        _ => unreachable!(),
    }
}
pub(super) fn key(entry: &[u8]) -> Key {
    (record(tag(field(entry, 0))), digest(field(entry, 1)))
}
fn dangling() -> Error {
    error("Dangling", "digest")
}

pub(super) fn links(
    (kind, _): Key,
    b: &[u8],
    mut visit: impl FnMut(Key, &[u8]) -> Result<()>,
) -> Result<()> {
    let mut link = |kind, raw: &[u8]| visit((kind, digest(raw)), raw);
    match kind {
        Tag::Parameter => {}
        Tag::Meaning => {
            let semantics = field(b, 13);
            if tag(semantics) == 2 {
                link(Tag::Region, arg(semantics, 0))?;
            }
            for dep in items(field(b, 16)) {
                let kind = match tag(field(dep, 0)) {
                    0 => Tag::Meaning,
                    1 => Tag::Region,
                    _ => continue,
                };
                link(kind, field(dep, 1))?;
            }
        }
        Tag::Node => {
            link(Tag::Meaning, field(b, 1))?;
            for child in items(field(b, 4)) {
                link(Tag::Region, child)?;
            }
            for input in items(field(b, 5)) {
                link(reference(input)?.0, field(input, 1))?;
            }
        }
        Tag::Region => {
            for output in items(field(b, 7)) {
                let r = field(output, 1);
                link(reference(r)?.0, field(r, 1))?;
            }
        }
    }
    Ok(())
}
fn reference(b: &[u8]) -> Result<Key> {
    let id = key(b);
    if !matches!(id.0, Tag::Node | Tag::Parameter) {
        return Err(dangling());
    }
    Ok(id)
}
fn closure(root: Key, entries: &Table<'_>, bytes: Option<&[u8]>) -> Result<()> {
    if !entries.contains_key(&root) {
        return Err(dangling().at(bytes, bytes.map_or(&[][..], |b| field(b, 2))));
    }
    for (&origin, b) in entries {
        links(origin, b, |k, place| {
            if entries.contains_key(&k) {
                Ok(())
            } else {
                Err(dangling().at(bytes, place))
            }
        })
        .map_err(|e| e.at(bytes, b))?;
    }
    let mut finished = BTreeSet::new();
    let mut active = BTreeSet::new();
    let mut stack = Vec::new();
    let mut surplus = None;
    for start in std::iter::once(root).chain(entries.keys().copied()) {
        if finished.contains(&start) {
            continue;
        }
        if start != root {
            surplus.get_or_insert(entries[&start]);
        }
        stack.push((start, false));
        while let Some((k, exit)) = stack.pop() {
            if exit {
                active.remove(&k);
                finished.insert(k);
                continue;
            }
            if finished.contains(&k) {
                continue;
            }
            if !active.insert(k) {
                return Err(error("Cyclic", "digest").at(bytes, entries[&k]));
            }
            stack.push((k, true));
            links(k, entries[&k], |child, _| {
                stack.push((child, false));
                Ok(())
            })?;
        }
    }
    if let Some(place) = surplus {
        return Err(error("Surplus", "entry").at(bytes, place));
    }
    Ok(())
}

// The synthetic cycle cases supply their keys at the post-digest boundary.
#[cfg(test)]
pub(super) fn replay_closure(bytes: &[u8]) -> Result<()> {
    let mut entries = Table::new();
    for e in items(field(bytes, 3)) {
        let k = key(e);
        let b = field(e, 2);
        Value::read(k.0.name(), b).unwrap();
        assert!(entries.insert(k, b).is_none());
    }
    closure((Tag::Region, digest(field(bytes, 2))), &entries, None)
}

/// Check framing, local spelling, digests and the complete reference graph.
/// A structurally sound exchange is still untrusted for execution.
pub fn inspect(bytes: &[u8]) -> Result<Exchange<'_>> {
    envelope(bytes)?;
    Value::read("exchange", bytes)?;
    let table = field(bytes, 3);
    order(items(table).map(key))?;
    for entry in items(table) {
        let data = field(entry, 2);
        let base = data.as_ptr() as usize - bytes.as_ptr() as usize;
        Value::read(key(entry).0.name(), data).map_err(|mut e| {
            e.offset += base;
            e
        })?;
    }
    let mut entries = Table::new();
    for entry in items(table) {
        let (kind, id) = key(entry);
        let data = field(entry, 2);
        if field(data, 0) != schema() {
            return Err(error("ProfileUnknown", "schema").at(Some(bytes), field(data, 0)));
        }
        if kind.hash(data) != id {
            return Err(error("DigestMismatch", "entry").at(Some(bytes), field(entry, 1)));
        }
        entries.insert((kind, id), data);
    }
    let root = digest(field(bytes, 2));
    closure((Tag::Region, root), &entries, Some(bytes))?;
    Ok(Exchange {
        root,
        entries,
        bytes: Some(bytes),
    })
}
/// Assemble the exact reachable set, including any registered bodies. The
/// records are structurally checked. Use read_program for program admission.
pub fn assemble(root: Digest, records: &[Record]) -> Result<Exchange<'_>> {
    let supplied = records
        .iter()
        .map(|r| ((r.tag, *r.digest()), r))
        .collect::<BTreeMap<_, _>>();
    let mut entries = Table::new();
    let mut pending = vec![(Tag::Region, root)];
    let mut bytes = 8 + 4 * 8 + PROFILE.len() + 32 + 32 + 8;
    while let Some(k) = pending.pop() {
        if entries.contains_key(&k) {
            continue;
        }
        let rec = supplied
            .get(&k)
            .copied()
            .or_else(|| registry::body_record(&k))
            .ok_or_else(dangling)?;
        bytes = bytes
            .checked_add(8 + 8 + 3 * 8 + 12 + 32 + rec.bytes().len())
            .ok_or_else(limit)?;
        size(bytes as u64)?;
        entries.insert(k, rec.bytes());
        links(k, rec.bytes(), |id, _| {
            pending.push(id);
            Ok(())
        })?;
    }
    closure((Tag::Region, root), &entries, None)?;
    Ok(Exchange {
        root,
        entries,
        bytes: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn check_exchange_length_without_allocating_the_limit() {
        let max = limit_named("exchange_bytes");
        assert_eq!(size(max), Ok(()));
        assert_eq!(size(max + 1), Err(error("LimitExceeded", "exchange bytes")));
    }
    #[test]
    fn cycle_in_an_unreachable_component_precedes_surplus() {
        let root = (Tag::Region, [0; 32]);
        let separate = (Tag::Meaning, [1; 32]);
        let n = 0u64.to_le_bytes();
        let region = tuple(&[schema(), &n, &n, &n, &n, &n, &n, &n]);
        let mut meaning = vec![n.as_slice(); 17];
        let no_semantics = [0; 12];
        meaning[13] = &no_semantics;
        let cycle = tuple(&[&tuple(&[&[0; 12], &separate.1])]);
        meaning[16] = &cycle;
        let m = tuple(&meaning);
        let table = Table::from([(root, region.as_slice()), (separate, m.as_slice())]);
        assert_eq!(
            closure(root, &table, None).unwrap_err(),
            error("Cyclic", "digest")
        );
    }
}
