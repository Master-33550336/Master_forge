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
    /// Load the checked first parent and decode its manifest attachments.
    /// Only a verified parentless revision may return Ok(None). An unreadable
    /// parent must fail closed, even if the current table is empty.
    fn load_first_parent(
        &self,
        _revision: &Revision,
    ) -> Result<Option<(Revision, Vec<Entry>)>, crate::Error> {
        Err(REFUSED)
    }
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
    parent: Option<Revision>,
    detached: Vec<Entry>,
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
        let mut parent = None;
        let mut detached = vec![];
        if let Some((first, previous)) = authority.load_first_parent(&revision)? {
            if first.project != revision.project
                || first.manifest == revision.manifest
                || !authority.verified(&first, &previous)
            {
                return Err(REFUSED);
            }
            let live: std::collections::BTreeSet<_> =
                entries.iter().map(|e| (&e.address, e.kind)).collect();
            detached = previous
                .into_iter()
                .filter(|e| !live.contains(&(&e.address, e.kind)))
                .collect();
            parent = Some(first);
        }
        Ok(Self {
            authority,
            revision,
            entries,
            parent,
            detached,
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
            .filter(|e| e.kind == kind && address.matches(&e.address))
            .collect();
        if hits
            .iter()
            .any(|e| !allowed(&e.address) || !self.authority.applies(revision, e))
            || lost.iter().any(|e| {
                !allowed(&e.address)
                    || !self.parent.as_ref().is_some_and(|p| {
                        self.authority.allows(p, &e.address, kind) && self.authority.applies(p, e)
                    })
            })
        {
            return Answer::Refused(vec![]);
        }
        match (hits.as_slice(), lost.as_slice()) {
            ([], []) => Answer::Absent,
            ([], [_]) => Answer::Detached("removed"),
            ([e], []) => e.value::<T>().map_or(Answer::Unsupported, Answer::Value),
            _ => Answer::Refused(
                hits.iter()
                    .map(|e| e.address.clone())
                    .chain(lost.iter().map(|x| x.address.clone()))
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
        let mut targets = std::collections::BTreeSet::new();
        let mut removed = vec![];
        for (e, edit) in self.entries.iter().zip(edits) {
            if !self.authority.allows(old, &e.address, e.kind) {
                return Err(REFUSED);
            }
            let target = match edit {
                Edit::Detach(reason) => {
                    if reason != "removed" {
                        return Err(REFUSED);
                    }
                    removed.push(e);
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
            if !self.authority.maps(old, &e.address, &revision, &target)
                || !targets.insert((target, e.kind))
            {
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
        let child = Self::open(self.authority, revision, added)?;
        if child.parent.as_ref() != Some(old)
            || removed.iter().any(|old_entry| {
                !child.detached.iter().any(|e| {
                    e.address == old_entry.address
                        && e.kind == old_entry.kind
                        && e.object == old_entry.object
                        && e.schema == old_entry.schema
                })
            })
        {
            return Err(REFUSED);
        }
        Ok(child)
    }
}
