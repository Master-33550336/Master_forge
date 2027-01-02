//! Finish one local reservation. The protected file stays pending until
//! both the verified disposition and its log row are durable.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecoveryCause {
    Authority,
    Reservation,
    Position,
    Predecessor,
    Request,
    BodyDigest,
    LedgerDigest,
    LinkDigest,
    Disposition,
    CatalogFull,
    Unavailable,
}
impl From<rusqlite::Error> for RecoveryCause {
    fn from(_: rusqlite::Error) -> Self {
        Self::Unavailable
    }
}
type Check<T> = std::result::Result<T, RecoveryCause>;

struct Pending<'a> {
    operation: Operation,
    sequence: i64,
    body: Digest,
    request: &'a [u8],
}
impl<'a> Pending<'a> {
    fn read(previous: Position, bytes: &'a [u8]) -> Check<Self> {
        let (head, request) = bytes
            .split_first_chunk::<48>()
            .ok_or(RecoveryCause::Reservation)?;
        let sequence = i64::from_le_bytes(head[..8].try_into().unwrap());
        if previous.sequence.checked_add(1) != Some(sequence) {
            return Err(RecoveryCause::Position);
        }
        let length = u64::from_le_bytes(head[40..].try_into().unwrap());
        let (request, trailer) = request
            .split_at_checked(usize::try_from(length).map_err(|_| RecoveryCause::Reservation)?)
            .ok_or(RecoveryCause::Reservation)?;
        let name = operation(request).ok_or(RecoveryCause::Request)?;
        let operation = match (Operation::named(name), trailer) {
            (None | Some(Operation::Create | Operation::Reconcile), _) => {
                return Err(RecoveryCause::Request);
            }
            (Some(op), []) => op,
            (Some(Operation::Grant), [CANCEL_ONLY]) => Operation::GrantCancel,
            _ => return Err(RecoveryCause::Reservation),
        };
        // Entry::new always includes a caller flag and a nonempty ID.
        let tail = &request[8 + name.len()..];
        match tail {
            [0, _, ..] => {}
            [1, fields @ ..] if fields.len() > 48 + 16 => {}
            _ => return Err(RecoveryCause::Request),
        }
        Ok(Self {
            operation,
            sequence,
            body: head[8..40].try_into().unwrap(),
            request,
        })
    }
}

impl Control {
    pub(in crate::broker) fn recover(&self, db: &Connection) -> Check<()> {
        self.blocked.set(true);
        // Same lock order as reserve. Never reconcile on a stop-only handle.
        let tx = Transaction::new_unchecked(db, rusqlite::TransactionBehavior::Immediate)?;
        let _guard = self.lock().map_err(|_| RecoveryCause::Authority)?;
        let (previous, bytes) = self.authority().map_err(|_| RecoveryCause::Authority)?;
        self.confirmed.set(Some(previous));
        let state = self.verify_prefix(&tx, previous, None, !bytes.is_empty())?;
        let current = snapshot(&tx).map_err(|_| RecoveryCause::Unavailable)?;
        if bytes.is_empty() {
            if current != state {
                return Err(RecoveryCause::LedgerDigest);
            }
        } else {
            let settled = self.reconcile(&tx, previous, state, current, &bytes)?;
            crate::store::cut("before reconcile commit");
            tx.commit()?;
            crate::store::cut("after reconcile commit");
            self.save(settled, &[], false)
                .map_err(|_| RecoveryCause::Authority)?;
        }
        self.blocked.set(false);
        Ok(())
    }

    fn reconcile(
        &self,
        tx: &Connection,
        previous: Position,
        state: Digest,
        current: Digest,
        bytes: &[u8],
    ) -> Check<Position> {
        let pending = Pending::read(previous, bytes)?;
        let mut query = tx.prepare(
            "SELECT seq,request,body,outcome,result,state,digest FROM chain WHERE seq>? ORDER BY seq",
        )?;
        let mut rows = query.query([previous.sequence])?;
        let mut tip = previous;
        let mut resolved = false;
        let mut row = rows.next()?;
        if let Some(first) = row {
            if first.get::<_, i64>(0)? != pending.sequence {
                return Err(RecoveryCause::Position);
            }
            let request: Vec<u8> = first.get(1)?;
            if operation(&request) != Some(Operation::Reconcile.name()) {
                if request != pending.request {
                    return Err(RecoveryCause::Request);
                }
                let body: Vec<u8> = first.get(2)?;
                if body_digest(&body) != pending.body {
                    return Err(RecoveryCause::BodyDigest);
                }
                if first.get::<_, Vec<u8>>(5)? != current {
                    return Err(RecoveryCause::LedgerDigest);
                }
                let digest = link(
                    previous.digest,
                    pending.sequence,
                    &request,
                    &body,
                    &answered(first, 3)?,
                    current,
                );
                if first.get::<_, Vec<u8>>(6)? != digest {
                    return Err(RecoveryCause::LinkDigest);
                }
                tip = Position {
                    sequence: pending.sequence,
                    digest,
                };
                resolved = true;
                row = rows.next()?;
            }
        }
        // With no commit the entire live state must equal the verified
        // predecessor. Absence of a receipt alone proves nothing.
        if !resolved && current != state {
            return Err(RecoveryCause::LedgerDigest);
        }
        let sequence = tip.sequence.checked_add(1).ok_or(RecoveryCause::Position)?;
        let entry = Entry::new(Operation::Reconcile, None, &pending.sequence.to_le_bytes())
            .with(bytes)
            .with(if resolved { b"resolved" } else { b"released" });
        let done = Answered::of("Done", &());
        let digest = link(
            tip.digest,
            sequence,
            &entry.request,
            &entry.body,
            &done,
            current,
        );
        if let Some(log) = row {
            // A kill after SQL commit can leave exactly this one row beyond
            // the cut. A different or longer suffix is not ours to settle.
            if log.get::<_, i64>(0)? != sequence
                || log.get::<_, Vec<u8>>(1)? != entry.request
                || log.get::<_, Vec<u8>>(2)? != entry.body
                || log.get::<_, String>(3)? != done.outcome
                || log.get::<_, Vec<u8>>(4)? != done.result
                || log.get::<_, Vec<u8>>(5)? != current
                || log.get::<_, Vec<u8>>(6)? != digest
                || rows.next()?.is_some()
            {
                return Err(RecoveryCause::Disposition);
            }
        } else {
            let before = Pages::of(tx)?;
            insert(tx, sequence, &entry, &done, current, digest)
                .map_err(|_| RecoveryCause::Unavailable)?;
            // A stop or revocation must still be able to finish after a crash.
            if pending.operation.is_bound() && !self.room.holds(before, Pages::of(tx)?) {
                return Err(RecoveryCause::CatalogFull);
            }
        }
        Ok(Position { sequence, digest })
    }
}
