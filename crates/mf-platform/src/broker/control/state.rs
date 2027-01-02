//! StateCommitment@2 — local catalog state for the control chain (§56.17).
//!
//! The state is the 32-byte root of a binary sparse Merkle tree of depth
//! 256. It covers each row of each main SQLite table except "prefix",
//! "chain" and SQLite's internal tables (the table selection of the legacy
//! snapshot). Empty tables contribute no leaves. The schema is checked
//! separately on open. Temporary tables are never included.
//!
//! H(domain, bytes) is a 32-byte unkeyed BLAKE3 hash of the exact ASCII
//! domain constant below followed by bytes, without a separator or NUL.
//! All integer fields use little endian. A field is a u64 byte length
//! followed by exactly that many bytes. No count or padding is implicit.
//!
//! * Path = H(KEY, field(UTF-8 table name) || i64 SQLite rowid). Walk
//!   bytes from first to last and bits from most to least significant.
//!   Zero goes left, one goes right.
//! * Occupied leaf = H(LEAF, row). Row is the legacy row encoding, the
//!   ASCII byte R followed by every column of SELECT * in declaration
//!   order. An explicit INTEGER PRIMARY KEY is included like any other
//!   column. Do not add the implicit rowid to the value. Each column
//!   starts with one ASCII byte for its SQLite storage class. N is NULL,
//!   I precedes a signed i64, F precedes the 64 IEEE 754 bits of a double,
//!   T precedes a field of text bytes and B a field of blob bytes.
//! * Empty leaf E[0] = H(EMPTY, zero bytes of input). A branch is
//!   H(NODE, left digest || right digest). Thus E[h+1] is a branch with
//!   both children E[h]. The empty root is E[256]. No shortened path
//!   changes this rule. Replacing a row replaces its leaf, deleting it
//!   restores the empty leaf. A changed key removes the old leaf first.
//!   Only the final rows matter, independent of insertion order.
//!
//! The link uses BLAKE3 derive-key mode with context LINK below, over
//! previous 32-byte digest || i64 sequence || field(request) || unkeyed
//! BLAKE3(body) || field(outcome UTF-8) || field(result) || state root.
//! The initial predecessor is the existing scope identity. The earlier
//! prefix and control link 2 formats stay byte-identical. Link 2 uses
//! the legacy flat snapshot. Once a link 3 appears, all subsequent links
//! must use link 3. On recovery, recompute the current state from all rows
//! in the format identified by the verified link. A flat digest is never
//! a substitute for the root at a link 3 position.

pub(super) const KEY: &[u8] = b"mf-platform StateCommitment@2 key";
pub(super) const LEAF: &[u8] = b"mf-platform StateCommitment@2 leaf";
pub(super) const EMPTY: &[u8] = b"mf-platform StateCommitment@2 empty";
pub(super) const NODE: &[u8] = b"mf-platform StateCommitment@2 node";
pub(super) const LINK: &str = "mf-platform control link 3";

use super::*;
use std::sync::LazyLock;

fn hash(domain: &[u8], bytes: &[u8]) -> Digest {
    *blake3::Hasher::new()
        .update(domain)
        .update(bytes)
        .finalize()
        .as_bytes()
}
fn path(table: &str, rowid: i64) -> Digest {
    let mut h = blake3::Hasher::new();
    h.update(KEY);
    part(&mut h, table.as_bytes());
    *h.update(&rowid.to_le_bytes()).finalize().as_bytes()
}
fn branch(left: &Digest, right: &Digest) -> Digest {
    #[cfg(test)]
    work::BRANCHES.with(|b| b.set(b.get() + 1));
    let mut bytes = [0; NODE.len() + 64];
    bytes[..NODE.len()].copy_from_slice(NODE);
    bytes[NODE.len()..NODE.len() + 32].copy_from_slice(left);
    bytes[NODE.len() + 32..].copy_from_slice(right);
    *blake3::hash(&bytes).as_bytes()
}
static DEFAULTS: LazyLock<[Digest; 257]> = LazyLock::new(|| {
    let mut empty = [[0; 32]; 257];
    empty[0] = hash(EMPTY, &[]);
    for i in 0..256 {
        empty[i + 1] = branch(&empty[i], &empty[i]);
    }
    empty
});
fn bit(key: &Digest, depth: usize) -> usize {
    usize::from(key[depth / 8] >> (7 - depth % 8) & 1)
}
fn shared(a: &Digest, b: &Digest) -> usize {
    a.iter()
        .zip(b)
        .map(|(x, y)| x ^ y)
        .enumerate()
        .find(|(_, v)| *v != 0)
        .map_or(256, |(i, v)| 8 * i + v.leading_zeros() as usize)
}

/// Keep only leaves and actual forks. An edge remembers its digest at
/// both ends, including every empty sibling along its single-child path.
struct Edge {
    path: Digest,
    depth: usize,
    bottom: Digest,
    top: Digest,
    children: Option<Box<[Edge; 2]>>,
}
impl Edge {
    // A full rebuild knows all the leaves. Split sorted paths at the
    // first differing bit, so each occupied branch is hashed only once.
    fn build(leaves: &[(Digest, Digest)], start: usize) -> rusqlite::Result<Self> {
        let (key, value) = leaves[0];
        if leaves.len() == 1 {
            return Ok(Self::leaf(key, value, start));
        }
        let depth = shared(&key, &leaves[leaves.len() - 1].0);
        if depth == 256 {
            return Err(rusqlite::Error::InvalidQuery);
        }
        let mid = leaves.partition_point(|(key, _)| bit(key, depth) == 0);
        Ok(Self::fork(
            Box::new([
                Self::build(&leaves[..mid], depth + 1)?,
                Self::build(&leaves[mid..], depth + 1)?,
            ]),
            depth,
            start,
        ))
    }

    fn lift(mut self, start: usize) -> Self {
        self.top = self.bottom;
        for d in (start..self.depth).rev() {
            let empty = &DEFAULTS[255 - d];
            self.top = if bit(&self.path, d) == 0 {
                branch(&self.top, empty)
            } else {
                branch(empty, &self.top)
            };
        }
        self
    }
    fn leaf(path: Digest, bottom: Digest, start: usize) -> Self {
        Self {
            path,
            depth: 256,
            bottom,
            top: bottom,
            children: None,
        }
        .lift(start)
    }
    fn fork(children: Box<[Edge; 2]>, depth: usize, start: usize) -> Self {
        let bottom = branch(&children[0].top, &children[1].top);
        Self {
            path: children[0].path,
            depth,
            bottom,
            top: bottom,
            children: Some(children),
        }
        .lift(start)
    }
    fn patch(self, key: Digest, value: Option<Digest>, start: usize) -> Option<Self> {
        let split = shared(&self.path, &key);
        if split < self.depth {
            let Some(value) = value else {
                return Some(self);
            };
            let mut pair = Box::new([self.lift(split + 1), Self::leaf(key, value, split + 1)]);
            if bit(&key, split) == 0 {
                pair.swap(0, 1);
            }
            return Some(Self::fork(pair, split, start));
        }
        let Some(mut pair) = self.children else {
            return value.map(|v| Self::leaf(key, v, start));
        };
        let side = bit(&key, self.depth);
        let [left, right] = *pair;
        let (child, sibling) = if side == 0 {
            (left, right)
        } else {
            (right, left)
        };
        let Some(updated) = child.patch(key, value, self.depth + 1) else {
            return Some(sibling.lift(start));
        };
        *pair = if side == 0 {
            [updated, sibling]
        } else {
            [sibling, updated]
        };
        Some(Self::fork(pair, self.depth, start))
    }
}

#[derive(Default)]
pub(super) struct Tree(Option<Edge>);
impl Tree {
    pub(super) fn root(&self) -> Digest {
        self.0.as_ref().map_or(DEFAULTS[256], |edge| edge.top)
    }
    fn set(&mut self, table: &str, id: i64, bytes: Option<&[u8]>) {
        let key = path(table, id);
        let value = bytes.map(|row| hash(LEAF, row));
        self.0 = match self.0.take() {
            None => value.map(|v| Edge::leaf(key, v, 0)),
            Some(edge) => edge.patch(key, value, 0),
        };
    }
}

fn encode(row: &rusqlite::Row<'_>, first: usize, out: &mut Vec<u8>) -> rusqlite::Result<()> {
    #[cfg(test)]
    work::count(1);
    out.clear();
    out.push(b'R');
    for column in first..row.as_ref().column_count() {
        match row.get_ref(column)? {
            ValueRef::Null => out.push(b'N'),
            ValueRef::Integer(x) => {
                out.push(b'I');
                out.extend(x.to_le_bytes());
            }
            ValueRef::Real(x) => {
                out.push(b'F');
                out.extend(x.to_le_bytes());
            }
            ValueRef::Text(x) => {
                out.push(b'T');
                field(out, x);
            }
            ValueRef::Blob(x) => {
                out.push(b'B');
                field(out, x);
            }
        }
    }
    Ok(())
}

pub(super) struct Snapshot {
    pub tree: Tree,
    pub flat: Digest,
}
impl Snapshot {
    pub(super) fn digest(&self, current: bool) -> Digest {
        if current { self.tree.root() } else { self.flat }
    }
}
fn tables(db: &Connection) -> rusqlite::Result<Vec<String>> {
    db.prepare(
        "SELECT name FROM main.sqlite_schema WHERE type='table' AND name NOT IN
            ('prefix','chain') AND name NOT LIKE 'sqlite_%' ORDER BY name",
    )?
    .query_map([], |r| r.get(0))?
    .collect()
}

pub(super) fn scan(db: &Connection) -> rusqlite::Result<Snapshot> {
    let mut leaves = Vec::new();
    let mut flat = blake3::Hasher::new();
    let mut bytes = Vec::new();
    for name in tables(db)? {
        flat.update(b"T");
        part(&mut flat, name.as_bytes());
        let mut query = db.prepare(&format!(
            "SELECT rowid,* FROM main.\"{}\" ORDER BY rowid",
            name.replace('"', "\"\"")
        ))?;
        let mut rows = query.query([])?;
        while let Some(row) = rows.next()? {
            encode(row, 1, &mut bytes)?;
            flat.update(&bytes);
            leaves.push((path(&name, row.get(0)?), hash(LEAF, &bytes)));
        }
    }
    leaves.sort_unstable_by_key(|(key, _)| *key);
    let tree = if leaves.is_empty() {
        Tree::default()
    } else {
        Tree(Some(Edge::build(&leaves, 0)?))
    };
    Ok(Snapshot {
        tree,
        flat: *flat.finalize().as_bytes(),
    })
}

// These triggers and their queue belong to this connection. Savepoint
// rollback discards the keys of rolled-back effects, including cascades.
pub(in crate::broker) fn track(db: &Connection) -> rusqlite::Result<()> {
    db.execute_batch(
        "PRAGMA recursive_triggers=ON;
        CREATE TEMP TABLE changed_rows(name TEXT,id INTEGER,PRIMARY KEY(name,id)) WITHOUT ROWID;",
    )?;
    for (i, name) in tables(db)?.iter().enumerate() {
        let table = name.replace('"', "\"\"");
        let literal = name.replace('\'', "''");
        let mark = |side: &str| {
            format!(
                "INSERT INTO changed_rows VALUES('{literal}',{side}.rowid) ON CONFLICT DO NOTHING;"
            )
        };
        let old = mark("OLD");
        let new = mark("NEW");
        db.execute_batch(&format!(
            "CREATE TEMP TRIGGER i{i} AFTER INSERT ON main.\"{table}\" BEGIN {new} END;
             CREATE TEMP TRIGGER d{i} AFTER DELETE ON main.\"{table}\" BEGIN {old} END;
             CREATE TEMP TRIGGER u{i} AFTER UPDATE ON main.\"{table}\" BEGIN {old} {new} END;"
        ))?;
    }
    Ok(())
}

impl Tree {
    pub(super) fn apply(&mut self, db: &Connection) -> rusqlite::Result<Digest> {
        let mut bytes = Vec::new();
        let mut query = db.prepare("SELECT name,id FROM temp.changed_rows")?;
        let mut rows = query.query([])?;
        while let Some(row) = rows.next()? {
            let name: String = row.get(0)?;
            let id: i64 = row.get(1)?;
            let mut find = db.prepare_cached(&format!(
                "SELECT * FROM main.\"{}\" WHERE rowid=?",
                name.replace('"', "\"\"")
            ))?;
            let found = find
                .query_row([id], |row| encode(row, 0, &mut bytes))
                .optional()?;
            self.set(&name, id, found.map(|_| bytes.as_slice()));
        }
        db.execute("DELETE FROM temp.changed_rows", [])?;
        Ok(self.root())
    }
}

#[cfg(test)]
mod tests;
