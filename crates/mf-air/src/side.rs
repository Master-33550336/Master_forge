//! Typed attachments on an immutable, verified revision. The store owns
//! object verification and current rights. A semantic digest is neither.
use mf_types::{ObjectId, ProjectId, SemDigest};
use std::{any::Any, sync::Arc};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Revision {
    pub project: ProjectId,
    pub manifest: ObjectId,
    pub record: ObjectId,
    pub profile: ObjectId,
    pub schema: [u8; 32],
    pub root: SemDigest,
}
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Address {
    Region(SemDigest),
    Node {
        region: SemDigest,
        node: SemDigest,
    },
    Occurrence {
        region: SemDigest,
        node: SemDigest,
        path: Vec<u64>,
        row: u64,
        port: u64,
    },
}
impl Address {
    fn matches(&self, other: &Self) -> bool {
        match (self, other) {
            (
                Self::Node { region: a, node: b },
                Self::Occurrence {
                    region: x, node: y, ..
                },
            ) => a == x && b == y,
            _ => self == other,
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    Names,
    Provenance,
    DisplayRoles,
    Evidence,
    Learning,
    Other(u64),
}
pub trait Attachment: Any + Send + Sync {
    const KIND: Kind;
    const SCHEMA: [u8; 32];
}
#[derive(Clone)]
pub struct Entry {
    pub address: Address,
    pub object: ObjectId,
    pub kind: Kind,
    pub schema: [u8; 32],
    value: Arc<dyn Any + Send + Sync>,
}
impl Entry {
    pub fn new<T: Attachment>(address: Address, object: ObjectId, value: T) -> Self {
        Self {
            address,
            object,
            kind: T::KIND,
            schema: T::SCHEMA,
            value: Arc::new(value),
        }
    }
    pub fn value<T: Attachment>(&self) -> Option<&T> {
        if T::KIND != self.kind || T::SCHEMA != self.schema {
            return None;
        }
        self.value.downcast_ref()
    }
}
/// Implemented by the owner of a checked store snapshot. Verify the profile,
/// record, manifest and complete attachment objects, including correspondence
/// of addresses and payloads. Recheck access and dependencies at each read.
pub trait Authority {
    fn verified(&self, revision: &Revision, entries: &[Entry]) -> bool;
    fn allows(&self, revision: &Revision, address: &Address, kind: Kind) -> bool;
    fn applies(&self, revision: &Revision, entry: &Entry) -> bool;
    fn maps(&self, parent: &Revision, old: &Address, child: &Revision, new: &Address) -> bool;
}
#[derive(Debug, PartialEq, Eq)]
pub enum Answer<'a, T> {
    Value(&'a T),
    Absent,
    Detached(&'a str),
    Unsupported,
    Refused(Vec<Address>),
}
pub enum Edit {
    Keep(Address),
    Detach(String),
    /// An independently verified replacement is among the new entries.
    Replace(Address),
}
pub struct Snapshot<'a> {
    authority: &'a dyn Authority,
    revision: Revision,
    entries: Vec<Entry>,
    detached: Vec<(Address, Kind, String)>,
}
const REFUSED: crate::Error =
    crate::Error::Invalid("verify the revision, attachment objects, addresses and current rights");
impl<'a> Snapshot<'a> {
    pub fn open(
        authority: &'a dyn Authority,
        revision: Revision,
        entries: Vec<Entry>,
    ) -> Result<Self, crate::Error> {
        if !authority.verified(&revision, &entries) {
            return Err(REFUSED);
        }
        Ok(Self {
            authority,
            revision,
            entries,
            detached: vec![],
        })
    }
    pub fn revision(&self) -> &Revision {
        &self.revision
    }
    pub fn side<T: Attachment>(
        &self,
        revision: &Revision,
        address: &Address,
        kind: Kind,
    ) -> Answer<'_, T> {
        let allowed = |a| self.authority.allows(revision, a, kind);
        if revision != &self.revision || !allowed(address) {
            return Answer::Refused(vec![]);
        }
        if matches!(kind, Kind::Other(_)) || kind != T::KIND {
            return Answer::Unsupported;
        }
        let hits: Vec<_> = self
            .entries
            .iter()
            .filter(|e| e.kind == kind && address.matches(&e.address))
            .collect();
        let lost: Vec<_> = self
            .detached
            .iter()
            .filter(|(a, k, _)| *k == kind && address.matches(a))
            .collect();
        if hits
            .iter()
            .any(|e| !allowed(&e.address) || !self.authority.applies(revision, e))
            || lost.iter().any(|(a, _, _)| !allowed(a))
        {
            return Answer::Refused(vec![]);
        }
        match (hits.as_slice(), lost.as_slice()) {
            ([], []) => Answer::Absent,
            ([], [(_, _, reason)]) => Answer::Detached(reason),
            ([e], []) => e.value::<T>().map_or(Answer::Unsupported, Answer::Value),
            _ => Answer::Refused(
                hits.iter()
                    .map(|e| e.address.clone())
                    .chain(lost.iter().map(|x| x.0.clone()))
                    .collect(),
            ),
        }
    }
    /// Each old entry has exactly one disposition in the verified table's
    /// order. Evidence is always supplied anew, never copied as an approval.
    pub fn edit(
        &self,
        revision: Revision,
        edits: Vec<Edit>,
        mut added: Vec<Entry>,
    ) -> Result<Self, crate::Error> {
        let old = &self.revision;
        if old.project != revision.project
            || old.manifest == revision.manifest
            || edits.len() != self.entries.len()
        {
            return Err(REFUSED);
        }
        let mut detached = self.detached.clone();
        for (e, edit) in self.entries.iter().zip(edits) {
            if !self.authority.allows(old, &e.address, e.kind) {
                return Err(REFUSED);
            }
            let target = match edit {
                Edit::Detach(reason) => {
                    if reason.is_empty() {
                        return Err(REFUSED);
                    }
                    detached.push((e.address.clone(), e.kind, reason));
                    continue;
                }
                Edit::Keep(a) => {
                    if matches!(e.kind, Kind::Evidence | Kind::Learning) {
                        return Err(REFUSED);
                    }
                    added.push(Entry {
                        address: a.clone(),
                        ..e.clone()
                    });
                    a
                }
                Edit::Replace(a) => {
                    if !added
                        .iter()
                        .any(|v| v.address == a && v.kind == e.kind && v.schema == e.schema)
                    {
                        return Err(REFUSED);
                    }
                    a
                }
            };
            if !self.authority.maps(old, &e.address, &revision, &target) {
                return Err(REFUSED);
            }
        }
        let mut unique = std::collections::BTreeSet::new();
        for e in &added {
            if !unique.insert((&e.address, e.kind))
                || !self.authority.allows(&revision, &e.address, e.kind)
                || !self.authority.applies(&revision, e)
            {
                return Err(REFUSED);
            }
        }
        detached.retain(|(a, k, _)| !unique.contains(&(a, *k)));
        let mut child = Self::open(self.authority, revision, added)?;
        child.detached = detached;
        Ok(child)
    }
}
