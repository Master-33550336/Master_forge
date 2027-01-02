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
