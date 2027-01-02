//! Delivery cursors and bounded snapshots use the same project sequence.
use super::*;
use mf_types::ProjectId;
use outcome::Route;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EventRow {
    pub seq: u64,
    pub origin: String,
    pub origin_seq: u64,
    pub kind: String,
    /// Stored digest of the event envelope. The payload itself stays private.
    pub payload: [u8; 32],
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Events {
    Page {
        watermark: u64,
        items: Vec<EventRow>,
    },
    Resync {
        incarnation: u64,
    },
}

// JOIN: opening project records. Keep the versioned fields and their order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ViewCursor {
    pub project: u64,
    pub incarnation: u64,
    pub after_seq: u64,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PageRequest {
    pub cursor: ViewCursor,
    pub viewport: u64,
    pub page: u64,
    pub max_items: u64,
    pub max_bytes: u64,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoundedPage {
    pub request: PageRequest,
    pub objects: Vec<[u8; 32]>,
    pub watermark: u64,
    pub next: Option<u64>,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resync {
    pub snapshot: BoundedPage,
    pub resume: ViewCursor,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum View {
    Page(BoundedPage),
    Resync(Resync),
}

impl Outcome for Events {
    const OPERATIONS: &'static [(&'static str, Route)] = &[("events", Route::Access)];
    fn write(&self, out: &mut Vec<u8>) {
        match self {
            Self::Page { watermark, items } => {
                false.write(out);
                watermark.write(out);
                items.write(out)
            }
            Self::Resync { incarnation } => {
                true.write(out);
                incarnation.write(out)
            }
        }
    }
    fn read(input: &mut &[u8]) -> Option<Self> {
        Some(if bool::read(input)? {
            Self::Resync {
                incarnation: u64::read(input)?,
            }
        } else {
            Self::Page {
                watermark: u64::read(input)?,
                items: Vec::read(input)?,
            }
        })
    }
}
impl Outcome for View {
    const OPERATIONS: &'static [(&'static str, Route)] = &[("view", Route::Access)];
    fn write(&self, out: &mut Vec<u8>) {
        match self {
            Self::Page(p) => {
                false.write(out);
                p.write(out)
            }
            Self::Resync(r) => {
                true.write(out);
                r.write(out)
            }
        }
    }
    fn read(input: &mut &[u8]) -> Option<Self> {
        Some(if bool::read(input)? {
            Self::Resync(Resync::read(input)?)
        } else {
            Self::Page(BoundedPage::read(input)?)
        })
    }
}

// JOIN: opening. Count the exact versioned tuple sizes without a second codec.
// Each field has a length word. The frame adds the v1 header and field 30.
fn frame_size(count: u64, next: bool, resync: bool) -> u64 {
    let record = |name: &str, fields: u64| 8 + 8 * (fields + 1) + name.len() as u64;
    let cursor = record("ViewCursor@1", 3) + 3 * 8;
    let request = record("PageRequest@1", 5) + cursor + 4 * 8;
    let objects = 8 + count * (8 + 32);
    let optional = 4 + 8 + if next { 8 + 8 } else { 0 };
    let mut n = record("BoundedPage@1", 4) + request + objects + 8 + optional;
    if resync {
        n += record("Resync@1", 2) + cursor;
    }
    let varint = (u64::BITS - n.leading_zeros()).div_ceil(7);
    20 + 2 + u64::from(varint) + n
}

fn snapshot(
    db: &Connection,
    present: bool,
    mut req: PageRequest,
    resume: ViewCursor,
) -> Result<View> {
    let moved = req.cursor != resume;
    if moved {
        req.cursor = resume;
        req.page = 0;
    }
    let budget = req.max_bytes.min(mf_wire::MAX_BYTES as u64);
    let max = req.max_items.min(mf_wire::MAX_OBJECTS as u64);
    if max == 0 || frame_size(0, false, moved) > budget {
        return Err(Error::PageTooSmall);
    }
    // A full non-final page fixes the stride for all its successors.
    let mut width = max;
    while width > 0 && frame_size(width, true, moved) > budget {
        width -= 1;
    }
    let stride = width.max(1);
    let mut objects = vec![];
    if present
        && let Some(offset) = req
            .page
            .checked_mul(stride)
            .and_then(|n| i64::try_from(n).ok())
    {
        objects = db
            .prepare("SELECT DISTINCT digest FROM cell ORDER BY digest LIMIT ? OFFSET ?")?
            .query_map(params![stride as i64 + 1, offset], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
    }
    let more = objects.len() as u64 > stride;
    if more {
        objects.pop();
    }
    if frame_size(objects.len() as u64, more, moved) > budget {
        return Err(Error::PageTooSmall);
    }
    // A resync has an extra envelope. Its next page must use this same stride.
    if moved && more {
        req.max_items = stride;
    }
    let snapshot = BoundedPage {
        request: req,
        objects,
        watermark: resume.after_seq,
        next: more.then(|| req.page + 1),
    };
    Ok(if moved {
        View::Resync(Resync { snapshot, resume })
    } else {
        View::Page(snapshot)
    })
}

impl Broker {
    pub(super) fn project_read<T: Outcome>(
        &self,
        c: Call,
        project: ProjectId,
        op: Operation,
        about: &[u8],
        read: impl FnOnce(&Connection, Option<i64>) -> Result<T>,
    ) -> Result<T> {
        self.ready()?;
        let entry = Entry::new(op, Some(c), &fresh()?)
            .with(project.raw().to_le_bytes())
            .with(about);
        self.access(
            c,
            op,
            &entry,
            |db| {
                check(db, c, Right::Read)?;
                if project != self.scope.project {
                    return Err(Error::NotFound);
                }
                read(db, self.project(db)?)
            },
            Answered::access,
        )?
    }

    /// Resume at the last row actually returned, even when the page filled.
    pub fn events(
        &self,
        c: Call,
        project: ProjectId,
        incarnation: u64,
        after_seq: u64,
        max: u32,
    ) -> Result<Events> {
        let mut about = incarnation.to_le_bytes().to_vec();
        about.extend(after_seq.to_le_bytes());
        about.extend(max.to_le_bytes());
        self.project_read(c, project, Operation::Events, &about, |db, key| {
            let resync = Events::Resync {
                incarnation: self.scope.incarnation,
            };
            if incarnation != self.scope.incarnation {
                return Ok(resync);
            }
            let (first, last): (Option<i64>, i64) = db.query_row(
                "SELECT (SELECT min(seq) FROM event WHERE project=?1),
                        coalesce((SELECT max(seq) FROM event WHERE project=?1),0)",
                [key],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            if after_seq > last as u64 || first.is_some_and(|n| after_seq < n as u64 - 1) {
                return Ok(resync);
            }
            let mut watermark = after_seq;
            let mut items = vec![];
            let mut stmt = db.prepare(
                "SELECT seq,origin,origin_seq,kind,envelope_hash FROM event
                WHERE project=? AND seq>? ORDER BY seq LIMIT ?",
            )?;
            let mut rows = stmt.query(params![
                key,
                after_seq as i64,
                max.min(mf_wire::MAX_OBJECTS as u32)
            ])?;
            while let Some(row) = rows.next()? {
                let seq = row.get::<_, i64>(0)? as u64;
                if seq != watermark + 1 {
                    return Ok(resync);
                }
                items.push(EventRow {
                    seq,
                    origin: row.get(1)?,
                    origin_seq: row.get::<_, i64>(2)? as u64,
                    kind: row.get(3)?,
                    payload: row.get(4)?,
                });
                watermark = seq;
            }
            Ok(Events::Page { watermark, items })
        })
    }

    pub fn view(&self, c: Call, req: PageRequest) -> Result<View> {
        let mut about = vec![];
        req.write(&mut about);
        self.project_read(
            c,
            ProjectId::from_raw(req.cursor.project),
            Operation::View,
            &about,
            |db, key| {
                if req.viewport != 0 {
                    return Err(Error::UnknownViewport);
                }
                let after_seq = db.query_row(
                    "SELECT coalesce(max(seq),0) FROM event WHERE project=?",
                    [key],
                    |r| r.get::<_, i64>(0),
                )? as u64;
                snapshot(
                    db,
                    key.is_some(),
                    req,
                    ViewCursor {
                        project: req.cursor.project,
                        incarnation: self.scope.incarnation,
                        after_seq,
                    },
                )
            },
        )
    }
}
