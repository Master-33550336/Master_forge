//! Project operations share the broker's delivery sequence and receipt store.
use super::*;
use mf_platform::{
    broker::{self, Events, View},
    store::RevisionType,
};
use mf_types::{
    Intent, ObjectId, ObjectType, RequestId,
    records::{BoundedPage, PageRequest, Record, Resync, ViewCursor},
};
use mf_wire::{Frame, MAX_DEPTH, MAX_OBJECTS, Message, WriterRecord};

impl Command<'_> {
    /// Recheck the current grant before a handler uses a prepared result.
    pub fn recheck(&mut self) -> Result<()> {
        let rights = rights(self.method)?;
        self.check((self.clock)()?, rights)
    }

    /// Publish only the exact bytes named by this command. The handler
    /// supplies the verified kind and licence, never a project or grant.
    pub fn publish(&mut self, bytes: &[u8], kind: RevisionType, license: &str) -> Result<ObjectId> {
        let intent = self.intent.ok_or(Error::NotFound)?;
        if ObjectType::BLOB.id_of(bytes) != intent.object {
            return Err(Error::Conflict);
        }
        self.recheck()?;
        let object = self.broker.stage_intent(self.call, bytes, kind, license)?;
        if object != intent.object {
            return Err(Error::Conflict);
        }
        self.commit()?;
        Ok(object)
    }

    fn commit(&mut self) -> Result<WriterRecord> {
        let intent = self.intent.ok_or(Error::NotFound)?;
        self.recheck()?;
        // Recheck the whole payload even on retry. A bare receipt lookup
        // cannot distinguish a different command with the same request ID.
        let bytes = self.broker.commit_intent(self.call, &intent)?;
        self.recheck()?;
        if self
            .broker
            .receipt_of(self.call, self.project, intent.request)?
            != Some(bytes)
        {
            return Err(Error::Unavailable);
        }
        let record = WriterRecord::checked(bytes).map_err(|_| Error::Unavailable)?;
        let receipt = record.read();
        if receipt.project() != self.project
            || receipt.request() != intent.request
            || receipt.object() != intent.object
        {
            return Err(Error::Unavailable);
        }
        Ok(record)
    }

    pub(in crate::root) fn bind(&mut self, intent: Intent) -> Result<()> {
        if self.method != Method::Submit || self.project != intent.project || self.intent.is_some()
        {
            return Err(Error::NotFound);
        }
        self.intent = Some(intent);
        Ok(())
    }

    pub(in crate::root) fn submit(&mut self, frame: Frame) -> Result<Frame> {
        Ok(Frame {
            request: frame.request,
            body: Message::Receipt(self.commit()?),
        })
    }

    fn snapshot(&self, mut page: PageRequest) -> Result<View> {
        if page.cursor.project != self.project.raw() {
            return Err(Error::NotFound);
        }
        let cap = u64::from(self.limits.frame_bytes);
        page.max_bytes = page.max_bytes.min(cap);
        page.max_items = page.max_items.min(cap).min(MAX_OBJECTS as u64);
        self.broker.view(
            self.call,
            broker::PageRequest {
                cursor: broker::ViewCursor {
                    project: page.cursor.project,
                    incarnation: page.cursor.incarnation,
                    after_seq: page.cursor.after_seq,
                },
                viewport: page.viewport,
                page: page.page,
                max_items: page.max_items,
                max_bytes: page.max_bytes,
            },
        )
    }

    fn page(&self, page: PageRequest) -> Result<Message> {
        let record = match self.snapshot(page)? {
            View::Page(p) => Record::from(bounded(p)),
            View::Resync(r) => Record::from(Resync {
                snapshot: bounded(r.snapshot),
                resume: cursor(r.resume),
            }),
        };
        record
            .encode(self.limits.frame_bytes as usize, MAX_DEPTH - 1)
            .map(Message::Canonical)
            .map_err(|_| Error::PageTooSmall)
    }

    pub(in crate::root) fn get_view(&mut self, frame: Frame) -> Result<Frame> {
        let body = match frame.body {
            Message::Canonical(bytes) => self.page(
                PageRequest::decode(&bytes, self.limits.frame_bytes as usize, MAX_DEPTH - 1)
                    .map_err(|_| Error::Conflict)?,
            )?,
            Message::GetView {
                project,
                viewport,
                page,
            } => {
                // Legacy callers supply no cursor. Resolve the current watermark
                // while retaining the project lock, then read the requested page.
                let mut req = listing(
                    ViewCursor {
                        project: project.raw(),
                        incarnation: 0,
                        after_seq: 0,
                    },
                    self.limits,
                );
                req.viewport = viewport;
                req.page = page;
                let data = match self.snapshot(req.clone())? {
                    View::Page(data) => data,
                    View::Resync(r) => {
                        req.cursor = cursor(r.resume);
                        match self.snapshot(req)? {
                            View::Page(data) => data,
                            View::Resync(_) => return Err(Error::Conflict),
                        }
                    }
                };
                Message::Summary {
                    objects: data.objects.into_iter().map(ObjectId::from_bytes).collect(),
                    watermark: data.watermark,
                }
            }
            _ => return Err(Error::NotFound),
        };
        Ok(Frame {
            request: frame.request,
            body,
        })
    }

    fn next_event(&self, at: ViewCursor) -> Result<Option<Message>> {
        match self
            .broker
            .events(self.call, self.project, at.incarnation, at.after_seq, 1)?
        {
            Events::Page {
                watermark,
                mut items,
            } => match items.pop() {
                None if watermark == at.after_seq => Ok(None),
                Some(row)
                    if items.is_empty()
                        && watermark == row.seq
                        && at.after_seq.checked_add(1) == Some(row.seq) =>
                {
                    Ok(Some(Message::Event {
                        project: self.project,
                        incarnation: at.incarnation,
                        sequence: row.seq,
                        detail: row.kind,
                    }))
                }
                _ => Err(Error::Unavailable),
            },
            Events::Resync { .. } => self.page(listing(at, self.limits)).map(Some),
        }
    }

    pub(in crate::root) fn watch(&mut self, frame: Frame) -> Result<Watch> {
        let Message::Watch {
            project,
            incarnation,
            after_seq,
        } = frame.body
        else {
            return Err(Error::NotFound);
        };
        let cursor = ViewCursor {
            project: project.raw(),
            incarnation,
            after_seq,
        };

        Ok(Watch {
            request: frame.request,
            call: self.call,
            cursor,
            limits: self.limits,
        })
    }
}

pub(in crate::root) struct Watch {
    request: RequestId,
    call: Call,
    cursor: ViewCursor,
    limits: Limits,
}

impl Watch {
    pub(in crate::root) fn project(&self) -> u64 {
        self.cursor.project
    }
    pub(in crate::root) fn pull(
        &mut self,
        project: &mut Project,
        clock: fn() -> Result<u64>,
    ) -> Result<Option<Frame>> {
        if self.cursor.project != project.id.raw() {
            return Err(Error::NotFound);
        }
        let mut command = Command {
            broker: &mut project.broker,
            project: project.id,
            method: Method::Watch,
            call: self.call,
            clock: &clock,
            limits: self.limits,
            intent: None,
        };
        command.recheck()?;
        let item = command.next_event(self.cursor.clone())?;
        command.recheck()?;
        self.call = command.call;
        if let Some(Message::Event { sequence, .. }) = &item {
            self.cursor.after_seq = *sequence;
        }
        Ok(item.map(|body| Frame {
            request: self.request,
            body,
        }))
    }
}

fn listing(cursor: ViewCursor, limits: Limits) -> PageRequest {
    PageRequest {
        cursor,
        viewport: 0,
        page: 0,
        max_items: MAX_OBJECTS as u64,
        max_bytes: limits.frame_bytes.into(),
    }
}
fn cursor(c: broker::ViewCursor) -> ViewCursor {
    ViewCursor {
        project: c.project,
        incarnation: c.incarnation,
        after_seq: c.after_seq,
    }
}
fn bounded(p: broker::BoundedPage) -> BoundedPage {
    let r = p.request;
    BoundedPage {
        request: PageRequest {
            cursor: cursor(r.cursor),
            viewport: r.viewport,
            page: r.page,
            max_items: r.max_items,
            max_bytes: r.max_bytes,
        },
        objects: p.objects,
        watermark: p.watermark,
        next: p.next,
    }
}
