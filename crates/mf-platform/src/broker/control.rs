//! Local authority assumes the installation key and record survived.
//! Rolling both storage and authority back together can go undetected.
mod index;
mod recovery;
mod state;
pub(super) use state::track;
use std::cell::RefCell;
#[cfg(test)]
pub(crate) mod work;
use super::*;
use crate::store::Room;
pub use recovery::RecoveryCause;
use rusqlite::{Transaction, types::ValueRef};
use std::{
    cell::Cell as Slot,
    collections::BTreeSet,
    fs::{self, File, OpenOptions},
    io::Write,
    path::PathBuf,
    sync::{Arc, Mutex},
};
type Digest = [u8; 32];
pub(super) type LocalStops = Arc<Mutex<Fences>>;
/// The stops that hold in this process alone, and hold back all other use of it.
/// There are two kinds, and they end in different ways.
#[derive(Default)]
pub(super) struct Fences {
    /// Stops of a node that were answered without the record of authority. The
    /// next request for such a node or for one below it writes the stop first.
    pub(super) answered: BTreeSet<u64>,
    /// An attempt whose stop report found no room holds back this process
    /// until the caller sends the report again.
    pub(super) refused: BTreeSet<Refused>,
}
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Refused {
    Attempt { attempt: u32, epoch: u64 },
}
impl Fences {
    pub(super) fn is_empty(&self) -> bool {
        self.answered.is_empty() && self.refused.is_empty()
    }
    pub(super) fn nodes(&self) -> BTreeSet<u64> {
        self.answered.clone()
    }
    pub(super) fn attempts(&self) -> impl Iterator<Item = (u32, u64)> + use<> {
        self.refused
            .clone()
            .into_iter()
            .map(|Refused::Attempt { attempt, epoch }| (attempt, epoch))
    }
}
#[derive(Clone)]
pub struct Local {
    pub control: PathBuf,
    pub project: PathBuf,
    pub backup: PathBuf,
    pub key: Digest,
    pub store_id: u128,
    pub generation: u64,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Position {
    pub sequence: i64,
    pub digest: Digest,
}
pub(crate) struct Control {
    path: PathBuf,
    key: Digest,
    pub(super) identity: Digest,
    room: Room,
    confirmed: Slot<Option<Position>>,
    blocked: Slot<bool>,
    pub(super) cause: Slot<Option<RecoveryCause>>,
    stamp: Slot<Option<(i64, u64)>>,
    tree: RefCell<state::Tree>,
    index: RefCell<index::Index>,
}
impl From<std::io::Error> for Error {
    fn from(_: std::io::Error) -> Self {
        Self::RecoveryOnly
    }
}
fn part(h: &mut blake3::Hasher, bytes: &[u8]) {
    h.update(&(bytes.len() as u64).to_le_bytes()).update(bytes);
}
/// One request as the chain keeps it. The request names the operation, its
/// caller and an ID that is never empty. The ID is one of these.
/// - The caller's request ID: decide, publish, seal.
/// - The key which makes the operation idempotent, the record it creates or
///   moves: the grant, proposal, campaign, work, run with its epoch, budget node,
///   assignment with its measurement or fact, the next epoch, the pin or the
///   scope. The root budget has the fixed node 0. A close and an uncertain end
///   of one node are two requests, and so are a stop and the later record of a
///   stop which only a process held.
/// - A fresh ID for each access. It repeats no effect, so a retry is another
///   access.
///
/// The body holds the time and every other input.
pub(crate) struct Entry {
    operation: Operation,
    request: Vec<u8>,
    body: Vec<u8>,
}
fn field(out: &mut Vec<u8>, bytes: &[u8]) {
    out.extend((bytes.len() as u64).to_le_bytes());
    out.extend(bytes);
}
/// The operation which a kept request names.
fn operation(request: &[u8]) -> Option<&str> {
    let (length, rest) = request.split_first_chunk::<8>()?;
    let name = rest.get(..usize::try_from(u64::from_le_bytes(*length)).ok()?)?;
    std::str::from_utf8(name).ok()
}
impl Entry {
    pub(crate) fn new(operation: Operation, caller: Option<Call>, id: &[u8]) -> Self {
        debug_assert!(!id.is_empty(), "{operation:?} needs a request ID");
        let (mut request, mut body) = (Vec::new(), Vec::new());
        field(&mut request, operation.name().as_bytes());
        request.push(caller.is_some() as u8);
        if let Some(c) = caller {
            request.extend(c.actor.bytes());
            request.extend(c.grant.to_le_bytes());
            field(&mut body, &c.now.to_le_bytes());
        }
        request.extend(id);
        Self {
            operation,
            request,
            body,
        }
    }
    pub(crate) fn with(mut self, value: impl AsRef<[u8]>) -> Self {
        field(&mut self.body, value.as_ref());
        self
    }
    /// Whether this request may use the space for closing work.
    pub(crate) fn closes(&self) -> bool {
        self.operation.closes()
    }
    /// A grant of only the right to cancel. It closes work if its row is no longer
    /// than the space for one stop allows, and else it is new work.
    pub(crate) fn for_a_stop(mut self) -> Self {
        let row = self.row(&Answered::of("Done", &()));
        if row <= crate::store::CLOSING_ROW {
            self.operation = Operation::GrantCancel;
        }
        self
    }
    /// The bytes of the row which keeps this request with this answer. A row of
    /// the chain has two digests and a short head beside them.
    pub(super) fn row(&self, answered: &Answered) -> u64 {
        let answer = answered.outcome.len().max(32) + answered.result.len();
        (self.request.len() + self.body.len() + answer + 128) as u64
    }
}
#[cfg(test)]
fn snapshot(db: &Connection) -> Result<Digest> {
    Ok(state::scan(db)?.flat)
}
/// The first form of a link. Catalogs of the first version keep their entries
/// in it. No new entry uses it.
fn first_link(previous: Digest, sequence: i64, command: &[u8], state: Digest) -> Digest {
    let mut h = blake3::Hasher::new();
    #[cfg(test)]
    work::count(0);
    h.update(&previous).update(&sequence.to_le_bytes());
    part(&mut h, command);
    h.update(&state);
    *h.finalize().as_bytes()
}
fn link(
    context: &str,
    previous: Digest,
    sequence: i64,
    request: &[u8],
    body: &[u8],
    answered: &Answered,
    state: Digest,
) -> Digest {
    #[cfg(test)]
    work::count(0);
    let mut h = blake3::Hasher::new_derive_key(context);
    h.update(&previous).update(&sequence.to_le_bytes());
    part(&mut h, request);
    h.update(blake3::hash(body).as_bytes());
    part(&mut h, answered.outcome.as_bytes());
    part(&mut h, &answered.result);
    h.update(&state);
    *h.finalize().as_bytes()
}
struct Tip {
    state: Digest,
    current: bool,
}

// SQLite changes data_version for commits by other connections and
// total_changes for this connection. Read both inside the catalog cut.
fn stamp(db: &Connection) -> rusqlite::Result<(i64, u64)> {
    Ok((
        db.query_row("PRAGMA main.data_version", [], |r| r.get(0))?,
        db.total_changes(),
    ))
}
fn stored_head(db: &Connection) -> rusqlite::Result<Option<Position>> {
    for table in ["chain", "prefix"] {
        if let Some(pos) = db
            .query_row(
                &format!("SELECT seq,digest FROM {table} ORDER BY seq DESC LIMIT 1"),
                [],
                |row| {
                    Ok(Position {
                        sequence: row.get(0)?,
                        digest: row.get(1)?,
                    })
                },
            )
            .optional()?
        {
            return Ok(Some(pos));
        }
    }
    Ok(None)
}

fn verify_link(
    current: bool,
    digest: Digest,
    compute: impl Fn(&str) -> Digest,
) -> std::result::Result<bool, RecoveryCause> {
    if compute(state::LINK) == digest {
        return Ok(true);
    }
    if !current && compute("mf-platform control link 2") == digest {
        return Ok(false);
    }
    Err(RecoveryCause::LinkDigest)
}

const CANCEL_ONLY: u8 = 0x01;

/// Local reservation format (§56.17, line 11401). The settled position
/// beside the reservation is its predecessor. The authenticated record
/// holds the next sequence (i64 LE), body digest (32 bytes), request length
/// (u64 LE) and request. The answer is not yet known.
///
/// Only a new cancel-only grant appends 0x01 after the request, inside the
/// same authentication. Both grants use "grant" on the chain. No trailer
/// means an ordinary grant, including on older records. Reject every other
/// trailer. This keeps the catalog exception (§52.19 C11, line 3614) on
/// restart without changing the request or the grant's chain link.
fn reservation(sequence: i64, entry: &Entry) -> Vec<u8> {
    let mut out = sequence.to_le_bytes().to_vec();
    out.extend(body_digest(&entry.body));
    field(&mut out, &entry.request);
    if entry.operation == Operation::GrantCancel {
        out.push(CANCEL_ONLY);
    }
    out
}
fn body_digest(body: &[u8]) -> Digest {
    let mut bodies = blake3::Hasher::new();
    part(&mut bodies, body);
    *bodies.finalize().as_bytes()
}
impl Control {
    pub(super) fn new(root: &Path, scope: Scope, l: Local, room: Room) -> Result<Self> {
        let dir = l.control.canonicalize()?;
        for forbidden in [root, &l.project, &l.backup] {
            if dir.starts_with(forbidden.canonicalize()?) {
                return Err(Error::RecoveryOnly);
            }
        }
        let mut h = blake3::Hasher::new();
        h.update(b"local")
            .update(&scope.domain.raw().to_le_bytes())
            .update(&scope.project.raw().to_le_bytes());
        let path = dir.join(h.finalize().to_hex().as_str());
        h.update(&scope.incarnation.to_le_bytes())
            .update(&l.store_id.to_le_bytes())
            .update(&l.generation.to_le_bytes());
        Ok(Self {
            path,
            key: l.key,
            identity: *h.finalize().as_bytes(),
            room,
            confirmed: Slot::new(None),
            blocked: Slot::new(false),
            cause: Slot::new(None),
            stamp: Slot::new(None),
            tree: RefCell::default(),
            index: RefCell::default(),
        })
    }
    // The catalog lock follows the directory. Process fences follow the
    // checked scope, incarnation, store and generation at this authority.
    pub(super) fn process_stops(&self) -> LocalStops {
        static STOPS: Mutex<BTreeMap<Digest, LocalStops>> = Mutex::new(BTreeMap::new());
        let mut scopes = STOPS.lock().unwrap_or_else(|e| e.into_inner());
        scopes.retain(|_, stops| {
            Arc::strong_count(stops) > 1
                || !stops.lock().unwrap_or_else(|e| e.into_inner()).is_empty()
        });
        scopes.entry(self.identity).or_default().clone()
    }
    fn read(&self) -> Result<(Position, bool)> {
        self.authority()
            .map(|(pos, bytes)| (pos, !bytes.is_empty()))
    }
    fn authority(&self) -> Result<(Position, Vec<u8>)> {
        const FIXED: usize = 32 + 8 + 32;
        // The first form ends in a flag and the reserved digest. A present
        // reservation is always longer.
        const FIRST: usize = FIXED + 1 + 32;
        let meta = self.path.symlink_metadata()?;
        if !meta.is_file() || !(FIXED as u64 + 32..=4096).contains(&meta.len()) {
            return Err(Error::RecoveryOnly);
        }
        let bytes = fs::read(&self.path)?;
        let Some((body, tag)) = bytes.split_last_chunk::<32>() else {
            return Err(Error::RecoveryOnly);
        };
        if body.len() < FIXED
            || blake3::keyed_hash(&self.key, body) != *tag
            || body[..32] != self.identity
        {
            return Err(Error::RecoveryOnly);
        }
        Ok((
            Position {
                sequence: i64::from_le_bytes(body[32..40].try_into().unwrap()),
                digest: body[40..FIXED].try_into().unwrap(),
            },
            if body.len() == FIRST && body[FIXED] == 0 {
                Vec::new()
            } else {
                body[FIXED..].to_vec()
            },
        ))
    }
    // The directory inode survives atomic replacement of the position file.
    // Normal publication, cleanup and stop delivery share this lock.
    fn lock(&self) -> Result<File> {
        let directory = File::open(self.path.parent().unwrap())?;
        directory.lock()?;
        Ok(directory)
    }
    pub(super) fn clean_staging(&self) -> Result<()> {
        let _guard = self.lock()?;
        let prefix = format!("{}.", self.path.file_name().unwrap().to_string_lossy());
        let dir = self.path.parent().unwrap();
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            let name = entry.file_name();
            let Some(id) = name
                .to_str()
                .and_then(|v| v.strip_prefix(&prefix))
                .and_then(|v| v.strip_suffix(".next"))
            else {
                continue;
            };
            if (crate::store::is_upload(id) || id.parse::<u32>().is_ok())
                && entry.file_type()?.is_file()
            {
                fs::remove_file(entry.path())?;
            }
        }
        Ok(())
    }
    fn save(&self, pos: Position, pending: &[u8], create: bool) -> Result<()> {
        let mut body = self.identity.to_vec();
        body.extend(pos.sequence.to_le_bytes());
        body.extend(pos.digest);
        body.extend(pending);
        self.publish(&self.path, &body, create)?;
        self.confirmed.set(Some(pos));
        Ok(())
    }

    fn publish(&self, path: &Path, body: &[u8], create: bool) -> Result<()> {
        let tag = blake3::keyed_hash(&self.key, body);
        let temp = self
            .path
            .with_extension(format!("{}.next", crate::store::upload_uuid()?));
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(&temp)?;
        file.write_all(body)?;
        file.write_all(tag.as_bytes())?;
        file.sync_all()?;
        drop(file);
        if create {
            fs::hard_link(&temp, path)?;
            fs::remove_file(temp)?;
        } else {
            fs::rename(temp, path)?;
        }
        File::open(self.path.parent().unwrap())?.sync_all()?;
        Ok(())
    }
    pub(super) fn initialize(&self, tx: Transaction<'_>) -> Result<()> {
        let _guard = self.lock()?;
        if self.path.try_exists()? {
            return Err(Error::Conflict);
        }
        let entry = Entry::new(Operation::Create, None, &self.identity);
        state::track(&tx)?;
        self.tree.replace(state::scan(&tx)?.tree);
        let digest = self.append(&tx, 0, self.identity, &entry, &Answered::of("Done", &()))?;
        tx.commit()?;
        self.save(
            Position {
                sequence: 0,
                digest,
            },
            &[],
            true,
        )
    }
    pub(super) fn verify(&self, db: &Connection) -> Result<()> {
        self.verified(db, |_| Ok(()))
    }
    // Verification pins the WAL snapshot under the publication lock. A peer
    // may then publish a stop, but the read still sees only the verified cut.
    // Return owned metadata before any file work or write transaction.
    pub(super) fn verified<T>(
        &self,
        db: &Connection,
        read: impl FnOnce(&Connection) -> Result<T>,
    ) -> Result<T> {
        let tx = db.unchecked_transaction()?;
        {
            let _guard = self.lock()?;
            self.verify_locked(&tx)?;
        }
        #[cfg(test)]
        crate::store::cut("verified read");
        read(&tx)
    }
    pub(super) fn deliveries(&self, db: &Connection) -> Result<Vec<u64>> {
        self.verified(db, |tx| {
            Ok(tx
                .prepare("SELECT node FROM stop_delivery WHERE outcome='Pending'")?
                .query_map([], |row| row.get::<_, i64>(0).map(|n| n as u64))?
                .collect::<rusqlite::Result<_>>()?)
        })
    }
    fn verify_locked(&self, db: &Connection) -> Result<()> {
        if self.blocked.get() {
            return Err(Error::RecoveryOnly);
        }
        self.blocked.set(true);
        if let Err(cause) = self.check_head(db) {
            self.cause.set(Some(cause));
            return Err(Error::RecoveryOnly);
        }
        self.blocked.set(false);
        Ok(())
    }

    fn check_head(&self, db: &Connection) -> std::result::Result<(), RecoveryCause> {
        let (pos, pending) = self.read().map_err(|_| RecoveryCause::Authority)?;
        let prior = self.confirmed.get();
        if prior.is_none() {
            self.confirmed.set(Some(pos));
        }
        if pending {
            return Err(RecoveryCause::Reservation);
        }
        let stamp = stamp(db)?;
        if prior == Some(pos) && self.stamp.get() == Some(stamp) && stored_head(db)? == Some(pos) {
            return Ok(());
        }
        // The fast check refused. A valid extension must include our exact
        // predecessor; a changed earlier row also forces this full walk.
        let tip = self.verify_prefix(db, pos, prior, false)?;
        if prior.is_some_and(|p| p.sequence > pos.sequence) {
            return Err(RecoveryCause::Predecessor);
        }
        let snapshot = state::scan(db)?;
        if tip.state != snapshot.digest(tip.current) {
            return Err(RecoveryCause::LedgerDigest);
        }
        self.tree.replace(snapshot.tree);
        self.confirmed.set(Some(pos));
        self.stamp.set(Some(stamp));
        Ok(())
    }
    fn verify_prefix(
        &self,
        db: &Connection,
        pos: Position,
        prior: Option<Position>,
        pending: bool,
    ) -> std::result::Result<Tip, RecoveryCause> {
        let mut previous = self.identity;
        let mut state = None;
        let mut current = false;
        let mut index = index::Index::default();
        let mut i = 0;
        for (table, columns) in [
            ("prefix", "command"),
            ("chain", "request,body,outcome,result"),
        ] {
            let through = if pending && table == "chain" {
                pos.sequence
            } else {
                i64::MAX
            };
            let mut query = db.prepare(&format!(
                "SELECT seq,digest,state,{columns} FROM {table} WHERE seq<=? ORDER BY seq"
            ))?;
            let mut rows = query.query([through])?;
            while let Some(row) = rows.next()? {
                if row.get::<_, i64>(0)? != i {
                    return Err(RecoveryCause::Position);
                }
                let digest: Digest = row.get(1)?;
                let next: Digest = row.get(2)?;
                if table == "prefix" {
                    if first_link(previous, i, &row.get::<_, Vec<u8>>(3)?, next) != digest {
                        return Err(RecoveryCause::LinkDigest);
                    }
                } else {
                    let request: Vec<u8> = row.get(3)?;
                    let body: Vec<u8> = row.get(4)?;
                    let answer = answered(row, 5)?;
                    current = verify_link(current, digest, |context| {
                        link(context, previous, i, &request, &body, &answer, next)
                    })?;
                    index.add(i, &request, &body, &answer);
                }
                if prior.is_some_and(|p| p.sequence == i && p.digest != digest) {
                    return Err(RecoveryCause::Predecessor);
                }
                previous = digest;
                state = Some(next);
                i += 1;
            }
        }
        if i - 1 != pos.sequence {
            return Err(RecoveryCause::Position);
        }
        if previous != pos.digest {
            return Err(RecoveryCause::Predecessor);
        }
        self.index.replace(index);
        Ok(Tip {
            state: state.ok_or(RecoveryCause::Position)?,
            current,
        })
    }
    pub(super) fn position(&self) -> Option<Position> {
        self.confirmed.get()
    }
    /// Give back the answer which the chain keeps at one position.
    pub(super) fn recorded<T: Outcome>(
        &self,
        db: &Connection,
        sequence: i64,
    ) -> Result<std::result::Result<T, Refusal>> {
        let (answered, request) = self.verified(db, |db| {
            db.query_row(
                "SELECT outcome,result,request FROM chain WHERE seq=?",
                [sequence],
                |row| Ok((answered(row, 0)?, row.get::<_, Vec<u8>>(2)?)),
            )
            .optional()?
            .ok_or(Error::NotFound)
        })?;
        answered
            .recover(operation(&request).ok_or(Error::RecoveryOnly)?)
            .ok_or(Error::RecoveryOnly)
    }
    pub(super) fn update<T: Outcome>(
        &self,
        db: &Connection,
        entry: &Entry,
        effect: impl FnOnce(&Connection) -> Result<T>,
    ) -> Result<T> {
        self.settle(db, entry, effect, |result| {
            Answered::update(result, entry.operation)
        })
    }
    /// Run one request. Its position is reserved durably before the first
    /// effect, and nothing is answered before that position is settled. A
    /// refusal rolls its effects back and settles the position as an abort. An
    /// effect for which the catalog has no room is refused in the same way.
    pub(crate) fn settle<T, E: From<Error>>(
        &self,
        db: &Connection,
        entry: &Entry,
        effect: impl FnOnce(&Connection) -> std::result::Result<T, E>,
        record: impl Fn(&std::result::Result<T, E>) -> Answered,
    ) -> std::result::Result<T, E> {
        let (reserved, _guard) = self.reserve(db, entry)?;
        let mut result = effect(&reserved.tx);
        let mut answered = record(&result);
        if result.is_ok()
            && !self.fits(
                &reserved.tx,
                reserved.before,
                reserved.sequence,
                entry,
                &answered,
            )?
        {
            result = Err(Error::CatalogFull(entry.operation.purpose()).into());
            answered = record(&result);
        }
        self.conclude(reserved, entry, &answered, result.is_ok())?;
        result
    }
    fn reserve<'a>(&self, db: &'a Connection, entry: &Entry) -> Result<(Reserved<'a>, File)> {
        // Take SQLite's writer slot before the publication lock everywhere.
        // The transaction is empty and only serializes until the reservation.
        let tx = Transaction::new_unchecked(db, rusqlite::TransactionBehavior::Immediate)?;
        let guard = self.lock()?;
        self.verify_locked(&tx)?;
        let previous = self.confirmed.get().ok_or(Error::RecoveryOnly)?;
        let sequence = previous
            .sequence
            .checked_add(1)
            .ok_or(Error::RecoveryOnly)?;
        // Refuse a full catalog while nothing is reserved. A request which begins
        // can always be settled, for the row of its longest abort fits.
        let before = Pages::of(&tx)?;
        let abort = Answered::update::<()>(&Err(Error::RecoveryOnly), entry.operation);
        if !entry.operation.closes() && !self.room.is_open(before)
            || !self.fits(&tx, before, sequence, entry, &abort)?
        {
            // total_changes counts the rolled-back size probe as well.
            // No effect has run and the verified rows are unchanged.
            self.stamp.set(Some(stamp(&tx)?));
            return Err(Error::CatalogFull(entry.operation.purpose()));
        }
        // Every way out before the settlement leaves the position unresolved.
        self.blocked.set(true);
        self.save(previous, &reservation(sequence, entry), false)?;
        crate::store::cut("after reservation");
        tx.execute_batch("SAVEPOINT effect")?;
        let reserved = Reserved {
            tx,
            previous,
            sequence,
            before,
        };
        Ok((reserved, guard))
    }
    /// Whether the catalog has room for all that the transaction wrote and for the
    /// row of its answer. An ordinary request also spares the closing space.
    fn fits(
        &self,
        tx: &Connection,
        before: Pages,
        sequence: i64,
        entry: &Entry,
        answered: &Answered,
    ) -> Result<bool> {
        let operation = entry.operation;
        if !operation.is_bound() {
            return Ok(true);
        }
        let now = with_row(tx, sequence, entry, answered)?;
        Ok((operation.closes() || self.room.spares_closing(now)) && self.room.holds(before, now))
    }
    fn conclude(
        &self,
        reserved: Reserved<'_>,
        entry: &Entry,
        answered: &Answered,
        keep: bool,
    ) -> Result<()> {
        let Reserved {
            tx,
            previous,
            sequence,
            ..
        } = reserved;
        if !keep {
            tx.execute_batch("ROLLBACK TO effect")?;
        }
        tx.execute_batch("RELEASE effect")?;
        let digest = self.append(&tx, sequence, previous.digest, entry, answered)?;
        crate::store::cut("before settlement");
        tx.commit()?;
        crate::store::cut("before position");
        self.save(Position { sequence, digest }, &[], false)?;
        crate::store::cut("after position");
        self.blocked.set(false);
        Ok(())
    }
}
/// A local transaction whose position is durably reserved.
struct Reserved<'a> {
    tx: Transaction<'a>,
    previous: Position,
    sequence: i64,
    before: Pages,
}
/// The size of the catalog with the row of one answer.
///
/// This is no effect. It writes only the row which the settlement writes in any
/// case, with empty digests, and takes it back at once. No transaction commits
/// it, so nobody ever sees it, and a kill here leaves nothing behind. No effect
/// of the request runs here.
fn with_row(tx: &Connection, sequence: i64, entry: &Entry, answered: &Answered) -> Result<Pages> {
    tx.execute_batch("SAVEPOINT size")?;
    let empty = Digest::default();
    let pages = insert(tx, sequence, entry, answered, empty, empty).and_then(|()| {
        crate::store::cut("row probe");
        Ok(Pages::of(tx)?)
    });
    tx.execute_batch("ROLLBACK TO size; RELEASE size")?;
    pages
}
fn insert(
    tx: &Connection,
    sequence: i64,
    entry: &Entry,
    answered: &Answered,
    state: Digest,
    digest: Digest,
) -> Result<()> {
    tx.execute(
        "INSERT INTO chain VALUES(?,?,?,?,?,?,?)",
        params![
            sequence,
            entry.request,
            entry.body,
            answered.outcome,
            answered.result,
            state,
            digest
        ],
    )?;
    Ok(())
}
fn answered(row: &rusqlite::Row<'_>, at: usize) -> rusqlite::Result<Answered> {
    Ok(Answered {
        outcome: row.get(at)?,
        result: row.get(at + 1)?,
    })
}
impl Control {
    fn append(
        &self,
        tx: &Connection,
        sequence: i64,
        previous: Digest,
        entry: &Entry,
        answer: &Answered,
    ) -> Result<Digest> {
        // The handle stays blocked throughout. If commit or publication
        // fails, no caller can use the tentative tree or index.
        let state = self.tree.borrow_mut().apply(tx)?;
        let digest = link(
            state::LINK,
            previous,
            sequence,
            &entry.request,
            &entry.body,
            answer,
            state,
        );
        insert(tx, sequence, entry, answer, state, digest)?;
        let mut query =
            tx.prepare("SELECT request,body,outcome,result,state,digest FROM chain WHERE seq=?")?;
        let mut rows = query.query([sequence])?;
        let row = rows.next()?.ok_or(Error::RecoveryOnly)?;
        let request: Vec<u8> = row.get(0)?;
        let body: Vec<u8> = row.get(1)?;
        let saved = answered(row, 2)?;
        if row.get::<_, Digest>(5)? != digest
            || link(
                state::LINK,
                previous,
                sequence,
                &request,
                &body,
                &saved,
                row.get(4)?,
            ) != digest
        {
            self.cause.set(Some(RecoveryCause::LinkDigest));
            return Err(Error::RecoveryOnly);
        }
        self.index
            .borrow_mut()
            .add(sequence, &request, &body, &saved);
        self.stamp.set(Some(stamp(tx)?));
        Ok(digest)
    }
}

#[cfg(all(test, any(target_os = "macos", target_os = "linux")))]
#[test]
fn a_reservation_precedes_every_effect() {
    let root = std::env::temp_dir().join(format!("mf-prefix-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    #[derive(PartialEq, Debug)]
    enum Cut {
        BeforeEffect,
        AfterEffect,
        AfterCommit,
    }
    let bytes = mf_types::Bytes::new;
    let config =
        crate::store::Config::new(Some(1.), bytes(1), bytes(1), bytes(1 << 30), bytes(1 << 20));
    let room = config.unwrap().room;
    for cut in [Cut::BeforeEffect, Cut::AfterEffect, Cut::AfterCommit] {
        let file = root.join(format!("position-{cut:?}"));
        let catalog = root.join(format!("catalog-{cut:?}"));
        let open = || Control {
            path: file.clone(),
            key: [23; 32],
            identity: [31; 32],
            room,
            confirmed: Slot::new(None),
            blocked: Slot::new(false),
            cause: Slot::new(None),
            stamp: Slot::new(None),
            tree: RefCell::default(),
            index: RefCell::default(),
        };
        let mut db = Connection::open(&catalog).unwrap();
        db.execute_batch(concat!(
            "CREATE TABLE prefix(seq INTEGER PRIMARY KEY,command BLOB,state BLOB,digest BLOB);",
            "CREATE TABLE effect(id INTEGER PRIMARY KEY);",
            include_str!("../store/chain.sql")
        ))
        .unwrap();
        let record = open();
        record.initialize(db.transaction().unwrap()).unwrap();
        let initial = record.position().unwrap();
        let entry = Entry::new(Operation::Effect, None, &[7; 16]).with(b"body");
        let write = |db: &Connection| {
            // The durable file already names the position, its predecessor,
            // the request and the body, while the catalog is unchanged.
            let held = fs::read(&file).unwrap();
            let mut body = blake3::Hasher::new();
            part(&mut body, &entry.body);
            for part in [
                &initial.digest[..],
                &1i64.to_le_bytes(),
                body.finalize().as_bytes(),
                &entry.request,
            ] {
                assert!(held.windows(part.len()).any(|bytes| bytes == part));
            }
            assert_eq!(record.read(), Ok((initial, true)));
            let count = |table| {
                let query = format!("SELECT count(*) FROM {table}");
                db.query_row(&query, [], |r| r.get::<_, i64>(0)).unwrap()
            };
            assert_eq!((count("effect"), count("chain")), (0, 1));
            if cut == Cut::BeforeEffect {
                panic!("stopped before the effect");
            }
            db.execute("INSERT INTO effect VALUES(1)", [])?;
            if cut == Cut::AfterEffect {
                panic!("stopped after the effect");
            }
            Ok(())
        };
        if cut == Cut::AfterCommit {
            let (reserved, _guard) = record.reserve(&db, &entry).unwrap();
            write(&reserved.tx).unwrap();
            let done = Answered::of("Done", &());
            record
                .append(&reserved.tx, 1, initial.digest, &entry, &done)
                .unwrap();
            reserved.tx.commit().unwrap();
        } else {
            let run = std::panic::AssertUnwindSafe(|| record.update(&db, &entry, write));
            std::panic::catch_unwind(run).unwrap_err();
        }
        // Neither this handle nor a new one may use the held position.
        assert_eq!(
            record.update(&db, &entry, |_| Ok(())),
            Err(Error::RecoveryOnly)
        );
        drop(db);
        let db = Connection::open(&catalog).unwrap();
        let restored = open();
        assert_eq!(restored.verify(&db), Err(Error::RecoveryOnly));
        assert_eq!(restored.position(), Some(initial));
        assert_eq!(
            db.query_row("SELECT count(*) FROM effect", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            i64::from(cut == Cut::AfterCommit)
        );
    }
    fs::remove_dir_all(root).unwrap();
}

#[cfg(test)]
impl Broker {
    /// Start the kill harness at an authenticated legacy tip with no project.
    pub(crate) fn legacy_fixture(&self) {
        let ctl = self.control().unwrap();
        let db = &self.store.db;
        db.execute_batch("DELETE FROM project; DELETE FROM chain")
            .unwrap();
        let state = snapshot(db).unwrap();
        let digest = first_link(ctl.identity, 0, b"create", state);
        db.execute(
            "INSERT INTO prefix VALUES(0,?,?,?)",
            params![b"create", state, digest],
        )
        .unwrap();
        ctl.save(
            Position {
                sequence: 0,
                digest,
            },
            &[],
            false,
        )
        .unwrap();
    }

    pub(crate) fn retained_fixture(&self) {
        let entry = Entry::new(Operation::Effect, None, b"retained");
        self.control().unwrap().update(&self.store.db, &entry, |db| {
            let project = self.write_project(db)?;
            db.execute(
                "INSERT INTO event VALUES(?,9,'peer',1,x'01','actor','revision',x'01',zeroblob(32))",
                [project],
            )?;
            Ok(())
        }).unwrap();
    }
}
