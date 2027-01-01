//! Packing 05. Object identity is always scoped to a typed payload.
//! The language checker supplies verified semantic identities separately.
use mf_types::{ObjectId, ObjectType, SemDigest};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, LazyLock},
};

#[cfg(test)]
mod fixture;
#[cfg(test)]
pub(super) use fixture::AddFixture;
mod layout;
mod pack;
mod publish;
pub use publish::{Publication, Revision};
mod read;
mod uses;
pub use layout::check_layout;
pub use uses::{Inverse, Use, Uses};
#[cfg(test)]
mod refusals;
#[cfg(test)]
pub(super) mod tests;

type Result<T> = std::result::Result<T, Error>;
type Data = Vec<u8>;
const MAX_OBJECT: usize = 1 << 26;
const PORTS: usize = 65536;
const ROWS: usize = 1 << 24;
const HEADER: &[u8] = b"MF-AIR\x05";
const REV: &[u8] = b"MF-REV\x01";
const AUX: &[u8] = b"mf-air-aux/03";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    Malformed(&'static str),
    Canonical(&'static str),
    Layout(&'static str),
    Limit,
    Header,
    Kind,
    Missing,
    Object,
    Root,
    Cyclic,
    Language(String),
}
impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Malformed(r) => write!(f, "Malformed: {r}"),
            Self::Canonical(r) => write!(f, "NotCanonical: {r}"),
            Self::Layout(r) => write!(f, "LayoutRefused: {r}"),
            Self::Limit => f.write_str("LimitExceeded: limit"),
            Self::Header => f.write_str("Unsupported: header"),
            Self::Kind => f.write_str("Unsupported: kind"),
            Self::Missing => f.write_str("Missing: object"),
            Self::Object => f.write_str("DigestMismatch: object"),
            Self::Root => f.write_str("DigestMismatch: root"),
            Self::Cyclic => f.write_str("Cyclic: object"),
            Self::Language(s) => f.write_str(s),
        }
    }
}
impl std::error::Error for Error {}

const SHORT: Error = Error::Malformed("short");
const NUMBER: Error = Error::Malformed("number");
const LINK: Error = Error::Canonical("link");
const TREE: Error = Error::Canonical("tree");
const STRICT: Error = Error::Canonical("strict");
const DICT: Error = Error::Canonical("dictionary");
const MANIFEST: Error = Error::Canonical("manifest");

struct Cursor<'a>(&'a [u8]);
impl<'a> Cursor<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        let (bytes, rest) = self.0.split_at_checked(n).ok_or(SHORT)?;
        self.0 = rest;
        Ok(bytes)
    }
    fn byte(&mut self) -> Result<u8> {
        Ok(self.take(1)?[0])
    }
    fn n(&mut self) -> Result<u64> {
        let mut n = 0;
        for shift in (0..64).step_by(7) {
            let byte = self.byte()?;
            if (shift == 63 && byte > 1) || (shift > 0 && byte == 0) {
                return Err(NUMBER);
            }
            n |= u64::from(byte & 127) << shift;
            if byte < 128 {
                return Ok(n);
            }
        }
        Err(NUMBER)
    }
    fn flag(&mut self) -> Result<bool> {
        match self.n()? {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err(Error::Malformed("flag")),
        }
    }
    fn id(&mut self) -> Result<ObjectId> {
        Ok(ObjectId::from_bytes(self.take(32)?.try_into().unwrap()))
    }
    fn blob(&mut self) -> Result<&'a [u8]> {
        let len = usize::try_from(self.n()?).map_err(|_| SHORT)?;
        self.take(len)
    }
    fn count(&mut self, limit: usize) -> Result<usize> {
        let n = usize::try_from(self.n()?).map_err(|_| Error::Limit)?;
        if n > limit {
            return Err(Error::Limit);
        }
        Ok(n)
    }
    fn many<T>(
        &mut self,
        limit: usize,
        mut f: impl FnMut(&mut Self) -> Result<T>,
    ) -> Result<Vec<T>> {
        let n = self.count(limit)?;
        if n > self.0.len() {
            return Err(SHORT);
        }
        let mut out = Vec::new();
        for _ in 0..n {
            out.push(f(self)?);
        }
        Ok(out)
    }
    fn end(&self) -> Result<()> {
        if self.0.is_empty() {
            Ok(())
        } else {
            Err(Error::Malformed("surplus"))
        }
    }
    fn profile(&mut self) -> Result<()> {
        if self.id()? != profile() {
            Err(Error::Header)
        } else {
            Ok(())
        }
    }
}

// Split only the outer language tuple needed by the storage grammar.
// JOIN: all embedded fields pass through the pinned /3 phase-2 reader.
fn fields(bytes: &[u8]) -> Result<Vec<&[u8]>> {
    let mut r = Cursor(bytes);
    let len = |r: &mut Cursor<'_>| {
        usize::try_from(u64::from_le_bytes(r.take(8)?.try_into().unwrap())).map_err(|_| SHORT)
    };
    let count = len(&mut r)?;
    if count > r.0.len() / 8 {
        return Err(SHORT);
    }
    let mut out = Vec::new();
    for _ in 0..count {
        let n = len(&mut r)?;
        out.push(r.take(n)?);
    }
    r.end()?;
    Ok(out)
}
fn fixed<const N: usize>(b: &[u8]) -> Result<[&[u8]; N]> {
    fields(b)?.try_into().map_err(|_| Error::Malformed("short"))
}
fn tag(b: &[u8]) -> Result<u32> {
    Ok(u32::from_le_bytes(
        b.get(..4).ok_or(SHORT)?.try_into().unwrap(),
    ))
}
fn tuple(parts: &[&[u8]]) -> Data {
    let mut out = (parts.len() as u64).to_le_bytes().to_vec();
    for b in parts {
        out.extend((b.len() as u64).to_le_bytes());
        out.extend(*b);
    }
    out
}
static PROFILE: LazyLock<(ObjectId, Data)> = LazyLock::new(|| {
    let schema = tuple(&[
        include_bytes!("../../../../../schemas/air-se3/v1.toml"),
        include_bytes!("../../../../../schemas/air-se3/README.md"),
    ]);
    let digest = blake3::derive_key("w1 air-se/3 schema", &schema);
    let bytes = tuple(&[b"air-core/3", b"air-se/3", &digest]);
    (ObjectType::BLOB.id_of(&bytes), bytes)
});
pub fn profile() -> ObjectId {
    PROFILE.0
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Manifest {
    pub parents: Vec<ObjectId>,
    pub generation: u64,
    pub record: ObjectId,
    pub root: SemDigest,
    pub lock: ObjectId,
    pub source: Option<ObjectId>,
    pub attachments: Vec<(u64, ObjectId)>,
}
impl Manifest {
    pub fn parse(bytes: &[u8]) -> Result<Self> {
        if bytes.len() > MAX_OBJECT {
            return Err(Error::Limit);
        }
        let mut r = Cursor(bytes);
        if r.take(7)? != REV {
            return Err(Error::Header);
        }
        let parents = r.many(16, Cursor::id)?;
        let generation = r.n()?;
        let record = r.id()?;
        let root = SemDigest::from_bytes(r.take(32)?.try_into().unwrap());
        r.profile()?;
        let lock = r.id()?;
        let source = r.flag()?.then(|| r.id()).transpose()?;
        let attachments = r.many(PORTS, |r| {
            let k = r.n()?;
            if k > 4 {
                return Err(Error::Kind);
            }
            Ok((k, r.id()?))
        })?;
        r.end()?;
        if parents.iter().collect::<BTreeSet<_>>().len() != parents.len()
            || parents.is_empty() != (generation == 0)
            || !attachments.windows(2).all(|p| p[0] < p[1])
            || attachments.iter().filter(|p| p.0 == 1).count() != 1
        {
            return Err(MANIFEST);
        }
        Ok(Self {
            parents,
            generation,
            record,
            root,
            lock,
            source,
            attachments,
        })
    }
    pub fn check_root(&self, root: SemDigest) -> Result<()> {
        if self.root != root {
            Err(Error::Root)
        } else {
            Ok(())
        }
    }
    pub fn check_generation(
        &self,
        mut generation: impl FnMut(ObjectId) -> Result<u64>,
    ) -> Result<()> {
        let mut next = 0;
        for &id in &self.parents {
            next = next.max(generation(id)?.checked_add(1).ok_or(MANIFEST)?);
        }
        if next != self.generation {
            return Err(MANIFEST);
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Link {
    Parameter(usize),
    Result(usize, usize),
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub meaning: ObjectId,
    pub results: Vec<Data>,
    pub attributes: Data,
    pub children: Vec<ObjectId>,
    pub inputs: Vec<Link>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Region {
    pub boundary: Data,
    pub parameters: Vec<Data>,
    pub rows: Vec<Row>,
    pub exits: Vec<Link>,
}
impl Region {
    fn port(&self, link: Link, at: usize) -> Result<&[u8]> {
        match link {
            Link::Parameter(p) => self.parameters.get(p),
            Link::Result(i, j) if i < at => self.rows.get(i).and_then(|r| r.results.get(j)),
            _ => None,
        }
        .map(Vec::as_slice)
        .ok_or(LINK)
    }
    fn order(&self) -> Result<()> {
        let mut seen = vec![false; self.rows.len()];
        let mut count = 0;
        let mut work: Vec<_> = self.exits.iter().rev().map(|&l| (l, false)).collect();
        while let Some((link, done)) = work.pop() {
            let Link::Result(i, _) = link else { continue };
            if done {
                if i != count {
                    return Err(Error::Canonical("order"));
                }
                count += 1;
            } else if !*seen.get(i).ok_or(LINK)? {
                seen[i] = true;
                work.push((link, true));
                work.extend(self.rows[i].inputs.iter().rev().map(|&l| (l, false)));
            }
        }
        if count != self.rows.len() {
            return Err(Error::Canonical("order"));
        }
        Ok(())
    }
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Summary {
    pub can_stop: bool,
    pub nondeterministic: bool,
}
#[derive(Clone, Debug)]
pub struct Loaded {
    pub root: SemDigest,
    pub region: Region,
    pub uses: Inverse,
    pub summary: Summary,
}
#[derive(Clone, Debug)]
pub struct Archive {
    objects: BTreeMap<ObjectId, (ObjectType, Data)>,
}

/// JOIN: the pinned AIR reader supplies semantic field checks and rebuilds
/// P,D,R from the expanded ordered links. Storage never selects a codec by trial.
pub trait Language {
    /// Caller-supplied allowance for decoding shared data into occurrences.
    /// Exhaustion is a resource refusal, never evidence against a design.
    fn expansion_bytes(&self) -> usize;
    fn field(&self, kind: &str, bytes: &[u8]) -> Result<()>;
    fn verify(
        &self,
        region: &Region,
        meanings: &BTreeMap<ObjectId, Data>,
        children: &BTreeMap<ObjectId, Loaded>,
    ) -> Result<(SemDigest, Summary)>;
}

#[derive(Clone, Debug)]
struct Packed {
    operation: ObjectId,
    strict: bool,
    results: Vec<Data>,
    attributes: Data,
    instance: Option<u64>,
    children: ObjectId,
    inputs: ObjectId,
}
fn boundary(bytes: &[u8]) -> Result<Vec<&[u8]>> {
    fields(fixed::<6>(bytes)?[5])
}
fn channel(port: &[u8]) -> Result<Option<&[u8]>> {
    let [ty, _, _] = fixed(port)?;
    if tag(ty)? != 2 {
        return Ok(None);
    }
    let [ch] = fixed(&ty[4..])?;
    Ok(Some(ch))
}
fn is_strict(port: &[u8]) -> bool {
    channel(port).is_ok_and(|v| v == Some(&[0; 12][..]))
}
fn instance(attrs: &[u8]) -> Result<Option<u64>> {
    let [_, opt] = fixed(attrs)?;
    match tag(opt)? {
        0 => {
            fixed::<0>(&opt[4..])?;
            Ok(None)
        }
        1 => {
            let [n] = fixed(&opt[4..])?;
            Ok(Some(u64::from_le_bytes(n.try_into().map_err(|_| SHORT)?)))
        }
        _ => Err(Error::Malformed("flag")),
    }
}
impl Region {
    fn channels(&self) -> Result<Vec<Data>> {
        let mut out = vec![];
        for p in boundary(&self.boundary)? {
            if let Some(ch) = channel(p)? {
                out.push(ch.to_vec());
            }
        }
        Ok(out)
    }
    fn shared(&self) -> Vec<usize> {
        let mut counts = vec![0u8; self.rows.len()];
        for row in &self.rows {
            let strict = row.results.last().is_some_and(|p| is_strict(p));
            for input in row.inputs.iter().rev().skip(usize::from(strict)) {
                if let Link::Result(i, _) = *input {
                    counts[i] = counts[i].saturating_add(1);
                }
            }
        }
        counts
            .iter()
            .enumerate()
            .filter_map(|(i, &n)| (n >= 8).then_some(i))
            .collect()
    }
}

fn number(out: &mut Data, mut n: u64) {
    while n >= 128 {
        out.push((n as u8) | 128);
        n >>= 7;
    }
    out.push(n as u8);
}
fn count(out: &mut Data, n: usize) {
    number(out, n as u64)
}
fn blob(out: &mut Data, b: &[u8]) {
    count(out, b.len());
    out.extend(b);
}
fn option(out: &mut Data, value: Option<u64>) {
    out.push(u8::from(value.is_some()));
    if let Some(n) = value {
        number(out, n);
    }
}

fn cuts(bytes: &[u8], lists: bool) -> Vec<usize> {
    let (low, high, mask) = if lists { (8, 64, 15) } else { (16, 256, 63) };
    let mut result = Vec::new();
    let mut start = 0;
    while start < bytes.len() {
        let end = (start + high).min(bytes.len());
        let mut spare = None;
        let mut chosen = None;
        for i in start + low..=end {
            if bytes[i - 1] & mask == 0 {
                chosen = Some(i);
                break;
            }
            if bytes[i - 1] & (mask >> 2) == 0 {
                spare = Some(i);
            }
        }
        start = chosen
            .or(spare.filter(|_| end < bytes.len()))
            .unwrap_or(end);
        result.push(start);
    }
    result
}
fn window(hashes: impl Iterator<Item = blake3::Hash>) -> Vec<usize> {
    let mut prefix = std::collections::VecDeque::new();
    let mut bytes = Vec::new();
    for hash in hashes {
        if prefix.len() == 8 {
            prefix.pop_front();
        }
        prefix.push_back(hash);
        let mut g = blake3::Hasher::new();
        for h in &prefix {
            g.update(h.as_bytes());
        }
        bytes.push(g.finalize().as_bytes()[0]);
    }
    cuts(&bytes, false)
}
fn parameter_cuts(ports: &[Data]) -> Vec<usize> {
    window(ports.iter().map(|p| {
        let mut b = vec![];
        blob(&mut b, p);
        blake3::hash(&b)
    }))
}
fn row_cuts<'a>(rows: impl Iterator<Item = &'a Packed>) -> Vec<usize> {
    window(rows.map(|row| {
        let mut b = row.operation.as_bytes().to_vec();
        b.push(u8::from(row.strict));
        count(&mut b, row.results.len());
        for p in &row.results {
            blob(&mut b, p);
        }
        blob(&mut b, &row.attributes);
        option(&mut b, row.instance);
        b.extend(row.children.as_bytes());
        b.extend(row.inputs.as_bytes());
        blake3::hash(&b)
    }))
}
fn gap_hash(n: u64) -> u8 {
    let mut data = vec![];
    number(&mut data, n);
    blake3::hash(&data).as_bytes()[0]
}
