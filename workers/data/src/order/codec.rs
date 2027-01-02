use super::{
    Boundary, Bounds, Component, Curriculum, Error, OrderCursor, OrderProgram, OrderRecord,
    Permutation, Reset, Result, Segment, Stage, Tail, Unit, Window, require,
};
use crate::records::{self, Tuple, count, field};
use mf_types::ObjectId;

impl From<records::Error> for Error {
    fn from(reason: records::Error) -> Self {
        match reason {
            records::Error::Limit => Self::Limit,
            _ => Self::Invalid("field counts and lengths"),
        }
    }
}

fn tuple<const N: usize>(mut data: &[u8]) -> Result<[&[u8]; N]> {
    require(count(&mut data)? == N, "tuple field count")?;
    let mut fields = [&[][..]; N];
    for item in &mut fields {
        *item = field(&mut data)?;
    }
    require(data.is_empty(), "trailing tuple bytes")?;
    Ok(fields)
}

fn list<T>(mut data: &[u8], read: impl Fn(&[u8]) -> Result<T>) -> Result<Vec<T>> {
    let n = count(&mut data)?;
    require(n <= data.len() / 8, "list count")?;
    let mut items = Vec::new();
    for _ in 0..n {
        let item = read(field(&mut data)?)?;
        items.try_reserve(1).map_err(|_| Error::Limit)?;
        items.push(item);
    }
    require(data.is_empty(), "trailing list bytes")?;
    Ok(items)
}

fn word(bytes: &[u8]) -> Result<u64> {
    Ok(u64::from_le_bytes(
        bytes
            .try_into()
            .map_err(|_| Error::Invalid("integer width"))?,
    ))
}
fn digest(bytes: &[u8]) -> Result<ObjectId> {
    Ok(ObjectId::from_bytes(
        bytes
            .try_into()
            .map_err(|_| Error::Invalid("digest width"))?,
    ))
}
fn sum(bytes: &[u8]) -> Result<(u32, Option<&[u8]>)> {
    let (tag, mut data) = bytes
        .split_first_chunk::<4>()
        .ok_or(Error::Invalid("tag width"))?;
    let payload = match count(&mut data)? {
        0 => None,
        1 => Some(field(&mut data)?),
        _ => return Err(Error::Invalid("sum payload count")),
    };
    require(data.is_empty(), "trailing sum bytes")?;
    Ok((u32::from_le_bytes(*tag), payload))
}
fn optional(bytes: &[u8]) -> Result<Option<ObjectId>> {
    match sum(bytes)? {
        (0, None) => Ok(None),
        (1, Some(id)) => Ok(Some(digest(id)?)),
        _ => Err(Error::Invalid("the option tag and payload")),
    }
}
fn unit(bytes: &[u8]) -> Result<Unit> {
    match sum(bytes)? {
        (0, Some(data)) => {
            let [length, stride, context, horizon, alignment, scored, tail] = tuple(data)?;
            Ok(Unit::Window(Window {
                length: word(length)?,
                stride: word(stride)?,
                context: word(context)?,
                horizon: word(horizon)?,
                alignment: word(alignment)?,
                scored: list(scored, word)?,
                tail: match sum(tail)? {
                    (0, None) => Tail::Drop,
                    (1, Some(pad)) => Tail::Pad(word(pad)?),
                    _ => return Err(Error::Invalid("window tail")),
                },
            }))
        }
        (1, None) => Ok(Unit::WholeRecord),
        (2, Some(chunk)) => Ok(Unit::CarriedSequence(word(chunk)?)),
        _ => Err(Error::Invalid("unit tag and payload")),
    }
}
fn program(data: &[u8]) -> Result<OrderProgram> {
    let [_, manifests, u, reset, permutation, bounds, updates] = tuple(data)?;
    let [weight, units, sort] = tuple(bounds)?;
    Ok(OrderProgram {
        manifests: list(manifests, digest)?,
        unit: unit(u)?,
        reset: match sum(reset)? {
            (0, None) => Reset::PerUnit,
            (1, None) => Reset::Carried,
            _ => return Err(Error::Invalid("reset mode")),
        },
        permutation: match sum(permutation)? {
            (0, None) => Permutation::Sequential,
            (1, None) => Permutation::Shuffled,
            _ => return Err(Error::Invalid("permutation mode")),
        },
        bounds: Bounds {
            max_weight: word(weight)?,
            max_units: word(units)?,
            max_sort_bytes: word(sort)?,
        },
        planned_updates: word(updates)?,
    })
}
fn segment(data: &[u8]) -> Result<Segment> {
    let [
        _,
        program,
        index,
        prev,
        revision,
        decision,
        branch,
        cut,
        boundary,
        components,
        stages,
        counters,
    ] = tuple(data)?;
    Ok(Segment {
        program: digest(program)?,
        index: word(index)?,
        predecessor: optional(prev)?,
        plan_revision: word(revision)?,
        decision: optional(decision)?,
        branch: word(branch)?,
        predecessor_cut: optional(cut)?,
        boundary: word(boundary)?,
        components: list(components, |data| {
            let [id, table, n] = tuple(data)?;
            Ok(Component {
                identity: digest(id)?,
                index_table: digest(table)?,
                units: word(n)?,
            })
        })?,
        stages: list(stages, |data| {
            let [start, end, batch, weights] = tuple(data)?;
            Ok(Stage {
                start: word(start)?,
                end: word(end)?,
                batch: word(batch)?,
                weights: list(weights, word)?,
            })
        })?,
        counters: list(counters, |data| {
            let [number, n] = tuple(data)?;
            Ok((word(number)?, word(n)?))
        })?,
    })
}
fn cursor(data: &[u8]) -> Result<OrderCursor> {
    let [
        _,
        program,
        chain,
        seed,
        boundary,
        k,
        i,
        counters,
        world,
        carry,
    ] = tuple(data)?;
    Ok(OrderCursor {
        program: digest(program)?,
        chain: list(chain, digest)?,
        seed: word(seed)?,
        boundary: match sum(boundary)? {
            (0, None) => Boundary::Zero,
            (1, Some(d)) => Boundary::InstalledInput(digest(d)?),
            (2, Some(d)) => Boundary::CommittedCut(digest(d)?),
            _ => return Err(Error::Invalid("cursor boundary")),
        },
        k: word(k)?,
        i: word(i)?,
        counters: list(counters, |data| {
            let [number, pass, slot] = tuple(data)?;
            Ok((word(number)?, word(pass)?, word(slot)?))
        })?,
        world: word(world)?,
        carry: optional(carry)?,
    })
}

impl OrderRecord {
    pub fn decode(bytes: &[u8], limit: usize) -> Result<Self> {
        if bytes.len() > limit {
            return Err(Error::Limit);
        }
        let mut header = bytes;
        count(&mut header)?;
        let record = match field(&mut header)? {
            b"OrderProgram@1" => Self::Program(program(bytes)?),
            b"Segment@1" => Self::Segment(segment(bytes)?),
            b"OrderCursor@1" => Self::Cursor(cursor(bytes)?),
            b"Curriculum@1" => {
                let [_, order, segments, rules] = tuple(bytes)?;
                Self::Curriculum(Curriculum {
                    order: digest(order)?,
                    segments: list(segments, digest)?,
                    rules: list(rules, digest)?,
                })
            }
            _ => return Err(Error::Invalid("the record kind and version")),
        };
        record.check()?;
        Ok(record)
    }
}

type Written = std::result::Result<(), records::Error>;
impl Tuple {
    fn word(&mut self, value: u64) -> Written {
        self.field(&value.to_le_bytes())
    }
    fn group(&mut self, n: usize, write: impl FnOnce(&mut Self) -> Written) -> Written {
        self.nested(|out| {
            out.count(n)?;
            write(out)
        })
    }
    fn list<T>(&mut self, values: &[T], write: impl Fn(&mut Self, &T) -> Written) -> Written {
        self.group(values.len(), |out| {
            for v in values {
                write(out, v)?;
            }
            Ok(())
        })
    }
    fn ids(&mut self, values: &[ObjectId]) -> Written {
        self.list(values, |out, d| out.field(d.as_bytes()))
    }
    fn words(&mut self, values: &[u64]) -> Written {
        self.list(values, |out, &n| out.word(n))
    }
    fn tag(&mut self, tag: u32, payload: Option<&[u8]>) -> Written {
        self.nested(|out| {
            out.put(&tag.to_le_bytes())?;
            out.count(usize::from(payload.is_some()))?;
            if let Some(p) = payload {
                out.field(p)?;
            }
            Ok(())
        })
    }
    fn optional(&mut self, d: Option<ObjectId>) -> Written {
        self.tag(
            u32::from(d.is_some()),
            d.as_ref().map(|v| v.as_bytes().as_slice()),
        )
    }
    fn components(&mut self, components: &[Component]) -> Written {
        self.list(components, |out, c| {
            out.group(3, |out| {
                out.field(c.identity.as_bytes())?;
                out.field(c.index_table.as_bytes())?;
                out.word(c.units)
            })
        })
    }
    fn stages(&mut self, stages: &[Stage], end: u64) -> Written {
        let n = stages.partition_point(|s| s.start < end);
        self.list(&stages[..n], |out, s| {
            out.group(4, |out| {
                out.word(s.start)?;
                out.word(s.end.min(end))?;
                out.word(s.batch)?;
                out.words(&s.weights)
            })
        })
    }
    fn unit(&mut self, u: &Unit) -> Written {
        match u {
            Unit::WholeRecord => self.tag(1, None),
            Unit::CarriedSequence(n) => self.tag(2, Some(&n.to_le_bytes())),
            Unit::Window(w) => self.nested(|out| {
                out.put(&0u32.to_le_bytes())?;
                out.count(1)?;
                out.group(7, |out| {
                    for value in [w.length, w.stride, w.context, w.horizon, w.alignment] {
                        out.word(value)?;
                    }
                    out.words(&w.scored)?;
                    match w.tail {
                        Tail::Drop => out.tag(0, None),
                        Tail::Pad(n) => out.tag(1, Some(&n.to_le_bytes())),
                    }
                })
            }),
        }
    }
}

impl OrderRecord {
    pub fn encode(&self, limit: usize) -> Result<Vec<u8>> {
        self.check()?;
        let (name, n): (&[u8], _) = match self {
            Self::Program(_) => (b"OrderProgram@1", 7),
            Self::Segment(_) => (b"Segment@1", 12),
            Self::Cursor(_) => (b"OrderCursor@1", 10),
            Self::Curriculum(_) => (b"Curriculum@1", 4),
        };
        let mut out = Tuple::start(n, limit)?;
        out.field(name)?;
        match self {
            Self::Program(p) => {
                out.ids(&p.manifests)?;
                out.unit(&p.unit)?;
                out.tag(u32::from(p.reset == Reset::Carried), None)?;
                out.tag(u32::from(p.permutation == Permutation::Shuffled), None)?;
                out.group(3, |out| {
                    out.word(p.bounds.max_weight)?;
                    out.word(p.bounds.max_units)?;
                    out.word(p.bounds.max_sort_bytes)
                })?;
                out.word(p.planned_updates)?;
            }
            Self::Segment(s) => {
                out.field(s.program.as_bytes())?;
                out.word(s.index)?;
                out.optional(s.predecessor)?;
                out.word(s.plan_revision)?;
                out.optional(s.decision)?;
                out.word(s.branch)?;
                out.optional(s.predecessor_cut)?;
                out.word(s.boundary)?;
                out.components(&s.components)?;
                out.stages(&s.stages, u64::MAX)?;
                out.list(&s.counters, |out, &(number, n)| {
                    out.group(2, |out| {
                        out.word(number)?;
                        out.word(n)
                    })
                })?;
            }
            Self::Cursor(c) => {
                out.field(c.program.as_bytes())?;
                out.ids(&c.chain)?;
                out.word(c.seed)?;
                match c.boundary {
                    Boundary::Zero => out.tag(0, None),
                    Boundary::InstalledInput(id) => out.tag(1, Some(id.as_bytes())),
                    Boundary::CommittedCut(id) => out.tag(2, Some(id.as_bytes())),
                }?;
                out.word(c.k)?;
                out.word(c.i)?;
                out.list(&c.counters, |out, &(number, pass, slot)| {
                    out.group(3, |out| {
                        out.word(number)?;
                        out.word(pass)?;
                        out.word(slot)
                    })
                })?;
                out.word(c.world)?;
                out.optional(c.carry)?;
            }
            Self::Curriculum(c) => {
                out.field(c.order.as_bytes())?;
                out.ids(&c.segments)?;
                out.ids(&c.rules)?;
            }
        }
        Ok(out.finish())
    }
}

/// Bare comparison list. A superseded plan contributes only its realized part.
pub(super) fn mixture(segments: &[&Segment], k: u64, limit: usize) -> Result<Vec<u8>> {
    let n = segments.partition_point(|s| s.boundary < k);
    let mut out = Tuple::start(n, limit)?;
    for (i, s) in segments[..n].iter().enumerate() {
        let end = segments.get(i + 1).map_or(k, |next| k.min(next.boundary));
        out.group(3, |out| {
            out.word(s.boundary)?;
            out.components(&s.components)?;
            out.stages(&s.stages, end)
        })?;
    }
    Ok(out.finish())
}
