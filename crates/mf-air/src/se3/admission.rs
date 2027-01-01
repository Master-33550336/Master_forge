//! Validate meanings before checking a program. No memo table survives a refusal.
use super::decode::{text, unsigned};
use super::wire::{arg, field, items, some, tag};
use super::*;
use crate::v3_types::*;
use std::collections::{BTreeMap, BTreeSet};
pub(super) mod claims;
mod numbers;
mod operation;
mod ports;
mod proof;
pub use proof::{ProofError, ProofReader};
mod region;
mod rules;
mod settings;
mod table;

// Section 6.6.1: enter sites in traversal order. Snapshot the current
// path at a refusal, independently of the call stack and byte layout.
#[derive(Default)]
struct Cursor(Vec<RuleSite>);
impl Cursor {
    fn start(&mut self, root: RuleSite) {
        self.0.clear();
        self.enter(root);
    }
    fn enter(&mut self, site: RuleSite) {
        self.0.push(site);
    }
    fn leave(&mut self) {
        self.0.pop();
    }
    fn capture(&self, mut e: Error) -> Error {
        e.place.extend(self.0.iter().rev().copied());
        e
    }
    fn failure(&self, check: &'static str, e: Error) -> Error {
        self.capture(e.site(RuleSite::Check(check)))
    }
    fn error(&self, name: &'static str, reason: &'static str) -> Error {
        self.failure(name, error(name, reason))
    }
}

// The exponent is nonnegative. Only -1, 0 and 1 can fit for exponents
// beyond checked_pow's input range.
fn power(x: i64, y: i64) -> Option<i64> {
    match x {
        -1 if y % 2 == 0 => Some(1),
        -1..=1 if y > 0 => Some(x),
        _ => x.checked_pow(y.try_into().ok()?),
    }
}

use exchange::{Table, key};
impl From<Refusal> for Error {
    fn from(e: Refusal) -> Self {
        Self {
            name: e.kind,
            reason: e.reason,
            offset: 0,
            place: vec![],
            source: Some(Box::new(e)),
        }
    }
}
// Multiplicity applies to data, while channel positions still belong to
// the full signature checked during binding.
fn data_results(sig: &Signature, copies: usize) -> usize {
    sig.results
        .iter()
        .map(|r| match r {
            ResultRule::One(p) => usize::from(!matches!(p.ty, Type::Token(_))),
            ResultRule::Repeat(p, _) if !matches!(p.ty, Type::Token(_)) => copies,
            _ => 0,
        })
        .sum()
}
fn count() -> Error {
    error("PortMismatch", "count")
}
fn shape() -> Error {
    error("ShapeMismatch", "shape")
}
fn role() -> Error {
    error("PortMismatch", "role")
}
fn state() -> Error {
    error("StateMisused", "state")
}
fn dangling() -> Error {
    error("Dangling", "port")
}
fn element() -> Error {
    error("Unsupported", "element type")
}
fn order() -> Error {
    error("OrderMismatch", "strict")
}
fn unsupported() -> Error {
    error("Unsupported", "operation")
}

#[derive(Default)]
pub struct Approvals {
    pub promises: BTreeSet<Digest>,
    pub keys: BTreeSet<Digest>,
}

fn records<'a>(entries: &Table<'a>, kind: Tag) -> impl Iterator<Item = (Digest, &'a [u8])> {
    entries
        .range((kind, [0; 32])..=(kind, [255; 32]))
        .map(|((_, d), b)| (*d, *b))
}
fn rows(region: &[u8], entries: &Table<'_>) -> Result<Vec<Digest>> {
    let mut stack: Vec<_> = items(field(region, 7))
        .map(|v| (key(field(v, 1)), false))
        .collect();
    stack.reverse();
    let mut out = vec![];
    let mut seen = BTreeSet::new();
    while let Some((k, done)) = stack.pop() {
        if done {
            out.push(k.1);
            continue;
        }
        if k.0 != Tag::Node || !seen.insert(k) {
            continue;
        }
        stack.push((k, true));
        let base = stack.len();
        stack.extend(items(field(entries[&k], 5)).map(|v| (key(v), false)));
        stack[base..].reverse();
    }
    Ok(out)
}
fn digest(s: &[u8]) -> Digest {
    s.try_into().expect("checked digest")
}
fn op<'a>(entries: &Table<'a>, row: Digest) -> &'a [u8] {
    let d = entries[&(Tag::Node, row)];
    entries[&(Tag::Meaning, digest(field(d, 1)))]
}

/// Read a program under its producing lock, without granting external rights.
pub fn read_program<'a>(bytes: &'a [u8], pins: &[Pin]) -> Result<Exchange<'a>> {
    read_with_approvals(bytes, pins, &Approvals::default())
}
pub fn read_with_approvals<'a>(
    bytes: &'a [u8],
    pins: &[Pin],
    rights: &Approvals,
) -> Result<Exchange<'a>> {
    program_with_reader(bytes, pins, rights, &mut ProofReader::default())
}
fn program_with_reader<'a>(
    bytes: &'a [u8],
    pins: &[Pin],
    rights: &Approvals,
    reader: &mut ProofReader,
) -> Result<Exchange<'a>> {
    let (exchange, checked) = check_exchange(bytes, pins, rights, reader)?;
    let root = exchange.entries[&(Tag::Region, *exchange.root())];
    check_program(&checked[exchange.root()], false).map_err(|e| e.at(Some(bytes), root))?;
    Ok(exchange)
}

/// Recomputed flags of one region for the stored summary.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RegionSummary {
    /// A row can stop (§9.1). A forced strict token alone does not count.
    pub can_stop: bool,
    /// A row here or in one of its children is nondeterministic.
    pub nondeterministic: bool,
}

/// Check a complete exchange through phase 6, including the lock and rights.
/// Returns every region by digest, including the root and definition bodies.
/// Use [`read_with_approvals`] to also check the root as a program (phase 7).
pub fn read_regions(
    bytes: &[u8],
    pins: &[Pin],
    rights: &Approvals,
) -> Result<BTreeMap<Digest, RegionSummary>> {
    regions_with_reader(bytes, pins, rights, &mut ProofReader::default())
}
fn regions_with_reader(
    bytes: &[u8],
    pins: &[Pin],
    rights: &Approvals,
    reader: &mut ProofReader,
) -> Result<BTreeMap<Digest, RegionSummary>> {
    let (_, checked) = check_exchange(bytes, pins, rights, reader)?;
    Ok(checked
        .into_iter()
        .map(|(id, region)| {
            (
                id,
                RegionSummary {
                    can_stop: region.stops.any(),
                    nondeterministic: region.nondeterministic,
                },
            )
        })
        .collect())
}

fn check_exchange<'a>(
    bytes: &'a [u8],
    pins: &[Pin],
    rights: &Approvals,
    reader: &mut ProofReader,
) -> Result<(Exchange<'a>, BTreeMap<Digest, region::Summary>)> {
    let exchange = inspect(bytes)?;
    Pin::new(PROFILE, Some(*schema()), Codec::Se3)?.check_lock(pins)?;
    let root = exchange.entries[&(Tag::Region, *exchange.root())];
    let at_root = |e: Error| e.at(Some(bytes), root);
    let checked = check_regions(&exchange, true, reader).map_err(at_root)?;
    rights.check(&exchange.entries, &checked).map_err(at_root)?;
    Ok((exchange, checked))
}

fn check_program(program: &region::Summary, submitted_open: bool) -> Result<()> {
    program.boundary.check_root()?;
    if program.key_ops || program.polymorphic || submitted_open {
        return Err(error("Unsupported", "open program"));
    }
    Ok(())
}

fn regions(exchange: &Exchange<'_>, program: bool) -> Result<BTreeMap<Digest, region::Summary>> {
    check_regions(exchange, program, &mut ProofReader::default())
}

fn body_data_count<'a>(ports: impl Iterator<Item = &'a [u8]>) -> usize {
    ports.filter(|p| tag(field(p, 0)) != 2).count()
}

fn check_regions(
    exchange: &Exchange<'_>,
    program: bool,
    reader: &mut ProofReader,
) -> Result<BTreeMap<Digest, region::Summary>> {
    let entries = &exchange.entries;
    let mut signatures = BTreeMap::new();
    for (d, m) in records(entries, Tag::Meaning) {
        let meaning = field(m, 13);
        let body = (tag(meaning) == 2).then(|| {
            let region = entries[&(Tag::Region, digest(arg(meaning, 0)))];
            body_data_count(items(field(region, 7)).map(|y| field(y, 0)))
        });
        signatures.insert(
            d,
            claims::checked_definition(m, body, reader).map_err(|e| {
                let at = e
                    .source
                    .as_ref()
                    .and_then(|s| s.binder)
                    .and_then(|n| items(field(field(m, 4), 4)).nth(n as usize))
                    .unwrap_or(m);
                // Proof offsets are relative to M, even on a cache hit.
                if e.offset != 0 {
                    let mut e = e;
                    let part = &m[e.offset..];
                    e.offset = 0;
                    e.at(exchange.bytes, part)
                } else {
                    e.at(exchange.bytes, at)
                }
            })?,
        );
    }
    // Build the region dependency graph without expanding the calls.
    let mut pending = BTreeMap::new();
    let mut parents: BTreeMap<Digest, Vec<Digest>> = BTreeMap::new();
    let mut ready = BTreeSet::new();
    let mut body_roots = BTreeSet::new();
    for (r, b) in records(entries, Tag::Region) {
        let ids = rows(b, entries)?;
        let mut dependencies = BTreeSet::new();
        for &id in &ids {
            let d = entries[&(Tag::Node, id)];
            dependencies.extend(items(field(d, 4)).map(digest));
            let semantics = field(op(entries, id), 13);
            if tag(semantics) == 2 {
                let body = digest(arg(semantics, 0));
                dependencies.insert(body);
                body_roots.insert(body);
            }
        }
        if dependencies.is_empty() {
            ready.insert(r);
        }
        pending.insert(r, (dependencies.len(), ids));
        for dep in dependencies {
            parents.entry(dep).or_default().push(r)
        }
    }
    let mut checked = BTreeMap::new();
    while let Some(r) = ready.pop_first() {
        let (_, nodes) = pending.remove(&r).unwrap();
        let summary = region::check(
            r,
            &nodes,
            entries,
            &signatures,
            |_, d| &checked[d],
            program && r == *exchange.root(),
            Some(exchange),
        )
        .map_err(|e| e.at(exchange.bytes, entries[&(Tag::Region, r)]))?;
        if (r == *exchange.root() || body_roots.contains(&r)) && summary.token != summary.strict {
            return Err(order());
        }
        if body_roots.contains(&r) {
            for (id, m) in records(entries, Tag::Meaning) {
                let meaning = field(m, 13);
                if tag(meaning) != 2 || arg(meaning, 0) != r {
                    continue;
                }
                let rule = field(m, 6);
                summary
                    .choices
                    .definition(&signatures[&id], &summary.boundary, rule)?;
            }
        }
        checked.insert(r, summary);
        for parent in parents.get(&r).into_iter().flatten() {
            let n = &mut pending.get_mut(parent).unwrap().0;
            *n -= 1;
            if *n == 0 {
                ready.insert(*parent);
            }
        }
    }
    if !pending.is_empty() {
        return Err(error("Cyclic", "digest"));
    }
    Ok(checked)
}
impl Approvals {
    fn check(
        &self,
        entries: &Table<'_>,
        checked: &BTreeMap<Digest, region::Summary>,
    ) -> Result<()> {
        for (id, m) in records(entries, Tag::Meaning) {
            if some(field(m, 14)).is_some() && !self.promises.contains(&id) {
                return Err(error("NotApproved", "promise"));
            }
            let meaning = field(m, 13);
            let uses_keys = (tag(meaning) == 2 && checked[&digest(arg(meaning, 0))].key_ops)
                || (tag(field(m, 6)) == 3
                    && items(field(arg(field(m, 6), 0), 1)).any(|inst| tag(inst) == 3));
            if uses_keys && !self.keys.contains(&id) {
                return Err(error("NotApproved", "key"));
            }
        }
        Ok(())
    }
}

mod writer;
pub use writer::{Input, Node, Program, Region};
