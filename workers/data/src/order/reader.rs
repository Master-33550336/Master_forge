//! Trusted reader over authorized, verified shard ranges.
mod manifest;
mod parquet;
use super::{
    Boundary, Draw, Error, OrderCursor, OrderProgram, OrderRecord, Replay, Reset, Result, Tail,
    Unit, VerifiedOrder, require,
};
pub use manifest::ReaderManifest;
use mf_types::{
    ObjectId, ObjectType,
    records::{ComponentPopulation, OpenStream},
};
use std::{collections::VecDeque, ops::Range};

#[derive(Clone, Copy)]
pub struct ReaderLimits {
    pub object: usize,
    pub depth: usize,
    pub sort: u64,
    pub prefetch: usize,
    pub bytes: usize,
}

#[derive(PartialEq, Eq)]
pub struct Visit {
    pub draw: Draw,
    pub record: u64,
    pub start: u64,
    pub span: u64,
    pub real: u64,
    pub reset: bool,
    pub targets: Vec<u64>,
    pub(super) payload: Vec<u8>,
}
impl Visit {
    pub fn valid(&self) -> impl Iterator<Item = bool> {
        (0..self.span).map(|i| i < self.real)
    }
}

pub struct Batch {
    predecessor: Boundary,
    pub(super) visits: Vec<Visit>,
    tokens: u64,
    charge: usize,
}

/// JOIN: W5 receipt record bytes, cut and attempt fence. This borrowed
/// view compares the committing attempt's delivery before a cut is made.
#[derive(Clone, Copy)]
pub struct Receipt<'a> {
    pub attempt: u64,
    pub predecessor: Boundary,
    pub update: u64,
    pub positions: &'a [Draw],
    pub masks: &'a [&'a [bool]],
    pub tokens: u64,
}
impl Batch {
    pub fn tokens(&self) -> u64 {
        self.tokens
    }
    pub fn visits(&self) -> &[Visit] {
        &self.visits
    }
    pub fn check_receipt(
        &self,
        attempt: u64,
        predecessor: Boundary,
        receipt: &Receipt<'_>,
    ) -> Result<()> {
        require(
            receipt.attempt == attempt
                && receipt.predecessor == predecessor
                && predecessor == self.predecessor,
            "the receipt attempt and predecessor",
        )?;
        require(
            receipt.tokens == self.tokens
                && self
                    .visits
                    .first()
                    .is_some_and(|v| v.draw.update + 1 == receipt.update),
            "the completed update and delivered token count",
        )?;
        require(
            self.visits
                .iter()
                .map(|v| v.draw)
                .eq(receipt.positions.iter().copied()),
            "the receipt positions",
        )?;
        require(
            receipt.masks.len() == self.visits.len()
                && self
                    .visits
                    .iter()
                    .zip(receipt.masks)
                    .all(|(v, mask)| v.valid().eq(mask.iter().copied())),
            "the receipt validity masks",
        )
    }
    pub fn check_reference(&self, expected: ObjectId, actual: ObjectId) -> Result<()> {
        require(expected == actual, "the verified batch reference")
    }
    pub fn check_delivery(&self, actual: &Self) -> Result<()> {
        require(
            self.predecessor == actual.predecessor
                && self.visits == actual.visits
                && self.tokens == actual.tokens,
            "the planned batch and its payloads",
        )
    }
}

struct Row {
    source: usize,
    index: usize,
    offset: u64,
    end: u64,
}

/// JOIN: the broker resolves the project grant, verified cut and source
/// permissions. Each range must come from the authorized immutable object.
pub trait StreamAccess {
    fn authorize(&mut self, request: &OpenStream) -> Result<()>;
    fn verified_len(&mut self, key: ObjectId) -> Result<usize>;
    fn read_verified(&mut self, key: ObjectId, range: Range<usize>) -> Result<Vec<u8>>;
}

pub struct Stream<'a> {
    request: &'a OpenStream,
    access: &'a mut dyn StreamAccess,
    sources: &'a [ReaderManifest<'a>],
    rows: Vec<Row>,
    program: &'a OrderProgram,
    inputs: &'a [ComponentPopulation],
    replay: Replay<'a>,
    issued: OrderCursor,
    pending: VecDeque<Batch>,
    limits: ReaderLimits,
    free: usize,
    failed: bool,
    #[cfg(test)]
    pub(super) collisions: bool,
}

fn charge(free: &mut usize, n: usize) -> Result<()> {
    *free = free.checked_sub(n).ok_or(Error::Limit)?;
    Ok(())
}
fn reserve<T>(free: &mut usize, n: usize) -> Result<Vec<T>> {
    charge(free, n.checked_mul(size_of::<T>()).ok_or(Error::Limit)?)?;
    let mut out = Vec::new();
    out.try_reserve_exact(n).map_err(|_| Error::Limit)?;
    Ok(out)
}

impl VerifiedOrder<'_> {
    pub fn open_stream<'a>(
        &'a self,
        request: &'a OpenStream,
        inputs: &'a [ComponentPopulation],
        sources: &'a [ReaderManifest<'a>],
        limits: ReaderLimits,
        access: &'a mut dyn StreamAccess,
    ) -> Result<Stream<'a>> {
        access.authorize(request)?;
        require(
            request
                .manifests
                .0
                .iter()
                .eq(sources.iter().map(|s| s.id.as_bytes())),
            "the requested manifests in source order",
        )?;
        require(
            &request.sampler == self.cursor.program.as_bytes()
                && request.seed == self.cursor.seed
                && &request.cursor
                    == OrderRecord::Cursor(self.cursor.clone())
                        .id(limits.object)?
                        .as_bytes(),
            "the sampler, seed and verified cursor",
        )?;
        require(
            (2..=4).contains(&limits.prefetch),
            "a prefetch depth from two through four",
        )?;
        let mut ids = sources.iter().map(|s| s.id).collect::<Vec<_>>();
        ids.sort_unstable();
        require(ids == self.program.manifests, "the resolved manifest set")?;
        let replay = self.replay(inputs, limits.object, limits.depth, limits.sort)?;
        let first = inputs.first().ok_or(Error::Invalid("the population"))?;
        manifest::validate_population(self.program, sources, first)?;
        require(
            inputs.iter().all(|p| p.population == first.population),
            "the frozen source and record order",
        )?;
        let count = sources
            .iter()
            .try_fold(0usize, |n, s| n.checked_add(s.rows.len()))
            .ok_or(Error::Limit)?;
        let mut space = limits.object;
        let mut rows = reserve(&mut space, count)?;
        let mut end = 0u64;
        for (source, manifest) in sources.iter().enumerate() {
            let mut offset = 0u64;
            for (index, row) in manifest.rows.iter().enumerate() {
                let n = match &self.program.unit {
                    Unit::Window(w) => w.starts(row.elements)?.eligible(),
                    _ => 1,
                };
                end = end.checked_add(n).ok_or(Error::Limit)?;
                rows.push(Row {
                    source,
                    index,
                    offset,
                    end,
                });
                offset = offset.checked_add(row.elements).ok_or(Error::Limit)?;
            }
        }
        Ok(Stream {
            request,
            access,
            sources,
            rows,
            program: self.program,
            inputs,
            replay,
            issued: self.cursor.clone(),
            pending: VecDeque::new(),
            limits,
            free: limits.bytes,
            failed: false,
            #[cfg(test)]
            collisions: false,
        })
    }
}

impl Stream<'_> {
    /// The cursor after full batches issued to the trusted consumer. Only
    /// a verified cut may promote these counters to a restart position.
    pub fn issued_cursor(&self) -> OrderRecord {
        OrderRecord::Cursor(self.issued.clone())
    }

    fn layout(&self, draw: Draw) -> Result<(usize, u64, u64, u64)> {
        let i = self.rows.partition_point(|r| r.end <= draw.item);
        let row = self
            .rows
            .get(i)
            .ok_or(Error::Invalid("the population index"))?;
        let length = self.sources[row.source].rows[row.index].elements;
        let start = self.inputs[draw.component as usize].population[draw.item as usize].start;
        let span = match &self.program.unit {
            Unit::Window(w) => w.context + w.length + w.horizon,
            _ => length,
        };
        Ok((i, start, span, span.min(length - start)))
    }

    /// Check a complete-batch exact end from a known, verified lineage.
    pub fn exact_end(
        mut self,
        base: Option<u64>,
        target: u64,
        permitted: &[u64],
        writable: &[u64],
    ) -> Result<u64> {
        let mut tokens = base.ok_or(Error::Invalid("a known starting token count"))?;
        require(target != 0 && target >= tokens, "the exact token target")?;
        let mut k = self.issued.k;
        require(!self.failed, "a fresh stream after a failed delivery")?;
        // Replay has already advanced past the pending queue. Only the
        // issued prefix is included in the caller's starting token count.
        let last = permitted.iter().copied().max().unwrap_or(k);
        loop {
            if tokens == target
                && permitted.contains(&k)
                && (k == self.issued.k || writable.contains(&k))
            {
                return Ok(k);
            }
            // An empty record can leave the same count at a later cut.
            require(k < last, "a permitted and writable terminal boundary")?;
            if let Some(batch) = self.pending.pop_front() {
                tokens = tokens.checked_add(batch.tokens).ok_or(Error::Limit)?;
                require(
                    tokens <= target,
                    "a token target on a complete batch boundary",
                )?;
            } else {
                let n = self
                    .replay
                    .batch_size()
                    .ok_or(Error::Invalid("a reachable exact token end"))?;
                for _ in 0..n {
                    let draw = self
                        .replay
                        .draw()?
                        .ok_or(Error::Invalid("a complete batch"))?;
                    tokens = tokens
                        .checked_add(self.layout(draw)?.3)
                        .ok_or(Error::Limit)?;
                    require(
                        tokens <= target,
                        "a token target on a complete batch boundary",
                    )?;
                }
            }
            k += 1;
        }
    }

    fn prepare(&mut self) -> Result<Option<Batch>> {
        let Some(count) = self.replay.batch_size() else {
            return Ok(None);
        };
        let mut free = self.free;
        let mut visits = reserve(&mut free, usize::try_from(count).map_err(|_| Error::Limit)?)?;
        let mut tokens = 0u64;
        for _ in 0..count {
            let draw = self
                .replay
                .draw()?
                .ok_or(Error::Invalid("a complete batch"))?;
            let (record, start, span, real) = self.layout(draw)?;
            let row = &self.rows[record];
            let source = &self.sources[row.source];
            let mut targets = vec![];
            let mut pad = None;
            if let Unit::Window(w) = &self.program.unit {
                let margin = w.context + w.horizon;
                let n = w.scored.partition_point(|&s| s + margin < real);
                targets = reserve(&mut free, n)?;
                targets.extend(w.scored[..n].iter().map(|&s| start + margin + s));
                if let Tail::Pad(value) = w.tail {
                    pad = Some(value);
                }
            }
            let mut payload = reserve(&mut free, word_offset(span, source.width)?)?;
            source.copy(
                row.offset + start,
                real,
                &mut payload,
                self.access,
                &mut free,
            )?;
            if real < span {
                let value = pad.ok_or(Error::Invalid("the padding value"))?;
                require(
                    value <= u64::MAX >> (64 - source.width * 8),
                    "a padding value of the declared width",
                )?;
                let word = value.to_le_bytes();
                for _ in real..span {
                    payload.extend_from_slice(&word[..source.width]);
                }
            }
            tokens = tokens.checked_add(real).ok_or(Error::Limit)?;
            visits.push(Visit {
                draw,
                record: record as u64,
                start,
                span,
                real,
                reset: self.program.reset == Reset::PerUnit,
                targets,
                payload,
            });
        }
        let charge = self.free - free;
        self.free = free;
        Ok(Some(Batch {
            predecessor: self.issued.boundary,
            visits,
            tokens,
            charge,
        }))
    }

    /// The source supplies broker-verified ranges. Recheck the current
    /// grant at dispatch and before release, including a cache hit.
    pub fn deliver(&mut self) -> Result<Option<Batch>> {
        require(!self.failed, "a fresh stream after a failed delivery")?;
        self.failed = true;
        self.access.authorize(self.request)?;
        #[cfg(test)]
        if self.collisions {
            self.replay.collide();
        }
        // The queue stays allocated across deliveries. Charge it once,
        // before reading the first range, and refund only issued contents.
        if self.pending.capacity() == 0 && self.replay.batch_size().is_some() {
            self.pending = reserve::<Batch>(&mut self.free, self.limits.prefetch)?.into();
        }
        while self.pending.len() < self.limits.prefetch {
            let Some(batch) = self.prepare()? else {
                break;
            };
            self.pending.push_back(batch);
        }
        let Some(batch) = self.pending.pop_front() else {
            self.failed = false;
            return Ok(None);
        };
        self.access.authorize(self.request)?;
        let mut next = self.issued.clone();
        for v in &batch.visits {
            let d = v.draw;
            let (_, pass, slot) = &mut next.counters[d.component as usize];
            require(
                d.update == next.k
                    && d.position == next.i
                    && d.rank == next.i % next.world
                    && d.pass == *pass
                    && d.slot == *slot,
                "the planned delivery and component counters",
            )?;
            next.i += 1;
            *slot += 1;
            if *slot == self.inputs[d.component as usize].index_table.len() as u64 {
                *slot = 0;
                *pass += 1;
            }
        }
        next.k += 1;
        self.issued = next;
        self.free += batch.charge;
        self.failed = false;
        Ok(Some(batch))
    }
}

fn word_offset(n: u64, width: usize) -> Result<usize> {
    usize::try_from(n)
        .ok()
        .and_then(|i| i.checked_mul(width))
        .ok_or(Error::Limit)
}
