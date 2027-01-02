#![forbid(unsafe_code)]
//! JOIN Replace the framing loop with the shared supervised worker loop.
use mf_reference::{
    Design, Element, Error, Number, ReferenceBudget, Report, Tensor, Type, arithmetic, reference,
    reference_with_budget,
};
use mf_types::{ObjectId, RequestId};
use mf_wire::{
    Codec, Frame, JOBS, MAX_BYTES, MAX_DEPTH, MAX_OBJECTS, Message, StreamError, record::*,
};
use std::{
    collections::BTreeMap,
    fs,
    io::{self, Read, Write},
    time::{Duration, Instant},
};

fn reason(e: Error) -> String {
    match e {
        Error::Unsupported(name) => format!("Unsupported({name})"),
        Error::StartNotLegal(port) => format!("StartNotLegal({port})"),
        other => other.kind().into(),
    }
}

fn assigned_budget(a: &Assignment, start: Instant) -> Result<Option<ReferenceBudget>, Error> {
    let amount = |meter| {
        a.limits
            .iter()
            .find(|v| v.meter() == meter)
            .map(Charge::amount)
    };
    match (amount(Meter::MemoryBytes), amount(Meter::WallNanoseconds)) {
        (None, None) => Ok(None),
        (Some(bytes), Some(ns)) => Ok(Some(ReferenceBudget {
            memory_bytes: bytes.try_into().map_err(|_| Error::ReferenceTooLarge)?,
            deadline: start
                .checked_add(Duration::from_nanos(ns))
                .ok_or(Error::ReferenceTooLarge)?,
        })),
        _ => Err(Error::ReferenceTooLarge),
    }
}

fn load(call: &Call, a: &Assignment) -> Result<(ObjectId, Design), String> {
    let id = ObjectId::from_bytes(call.artifact().try_into().map_err(|_| "InvalidArtifact")?);
    let entry = a
        .inputs
        .iter()
        .find(|o| o.object() == id.as_bytes())
        .ok_or("UnassignedArtifact")?;
    let path = id.to_hex();
    let info = fs::symlink_metadata(&path).map_err(|_| "MissingArtifact")?;
    if !info.is_file() || info.len() != entry.length() || info.len() > MAX_BYTES as u64 {
        return Err("InvalidArtifact".into());
    }
    let mut bytes = vec![];
    fs::File::open(path)
        .and_then(|f| f.take(MAX_BYTES as u64 + 1).read_to_end(&mut bytes))
        .map_err(|_| "InvalidArtifact")?;
    Ok((id, Design::decode(&bytes, id).map_err(reason)?))
}

fn inputs(call: &Call) -> Result<BTreeMap<String, Tensor>, &'static str> {
    call.inputs
        .iter()
        .map(|v| {
            if v.element() != Element::F32 {
                return Err("ShapeMismatch");
            }
            let ty = Type::Array(Element::F32, v.shape.iter().map(|&d| d as usize).collect());
            let data = v
                .words()
                .chunks_exact(4)
                .map(|b| Number::Float(f32::from_le_bytes(b.try_into().unwrap()) as f64))
                .collect();
            Ok((v.name().into(), Tensor { ty, data }))
        })
        .collect()
}

fn capture(c: &mut Capture, r: Report) -> Result<(), &'static str> {
    // The current sealed profile has only f32 tensors and no state roles.
    if !r.state.is_empty() {
        return Err("Unsupported(state)");
    }
    if r.outputs.len() > MAX_OBJECTS
        || r.outputs.iter().map(|o| o.data.len()).sum::<usize>() > MAX_BYTES / 8
    {
        return Err("OutputTooLarge");
    }
    let mut outputs = vec![];
    for (i, t) in r.outputs.iter().enumerate() {
        let Type::Array(_, d) = &t.ty else {
            return Err("ShapeMismatch");
        };
        let mut words = Vec::with_capacity(t.data.len() * 8);
        for &x in t.data.iter() {
            let Number::Float(f) = x else {
                return Err("ShapeMismatch");
            };
            words.extend(f.to_le_bytes())
        }
        outputs.push(Value {
            name: Some(format!("out.{i}")),
            element: Some(Element::F64 as i32),
            shape: d.iter().map(|&n| n as u32).collect(),
            words: Some(words),
        });
    }
    c.outputs = outputs;
    c.nonfinite = Some(r.nonfinite);
    Ok(())
}

/// Observations of a single run, kept until the next report or run. These are
/// clock readings only. The interpreter performs no warm-up or device sync.
struct Case {
    case: u64,
    repeats: u32,
    first: Option<Instant>,
    wall: Duration,
    times: Option<Vec<Duration>>,
    nonfinite: Option<u64>,
}
impl Case {
    fn new(case: u64, repeats: u32) -> Self {
        Self {
            case,
            repeats,
            first: None,
            wall: Duration::ZERO,
            times: Some(vec![]),
            nonfinite: Some(0),
        }
    }
    fn record(&mut self, start: Instant, end: Instant, sent: &Capture) {
        self.wall = end - *self.first.get_or_insert(start);
        self.nonfinite = self.nonfinite.and_then(|n| n.checked_add(sent.nonfinite()));
        if sent.refusal.is_some() {
            self.times = None;
        } else if let Some(times) = &mut self.times {
            times.push(end - start);
        }
    }
    fn report(self) -> Option<ExecReport> {
        let (median_half_ns, p95_ns) = match self.times {
            Some(times) => Some(middle_and_p95(times)?).unzip(),
            None => (None, None),
        };
        // This CPU interpreter is the backend. It measures neither memory peak.
        Some(ExecReport {
            case: Some(self.case),
            repeats: Some(self.repeats),
            nonfinite: Some(self.nonfinite?),
            wall_ns: Some(self.wall.as_nanos().try_into().ok()?),
            median_half_ns,
            p95_ns,
            device: Some("cpu".into()),
            backend_version: Some(concat!("mf-reference ", env!("CARGO_PKG_VERSION")).into()),
            ..Default::default()
        })
    }
}

/// Adding the middle two times gives the median in half nanoseconds, also
/// for odd counts where the same time is used twice.
fn middle_and_p95(mut times: Vec<Duration>) -> Option<(u64, u64)> {
    times.sort_unstable();
    let n = times.len();
    let low = times[n.checked_sub(1)? / 2].as_nanos();
    let high = times[n / 2].as_nanos();
    let rank = n.checked_mul(95)?.div_ceil(100);
    Some((
        (low + high).try_into().ok()?,
        times[rank - 1].as_nanos().try_into().ok()?,
    ))
}

struct Sender<W> {
    pipe: W,
    codec: Codec,
    request: RequestId,
    attempt: u64,
    sequence: u64,
}
impl<W: Write> Sender<W> {
    fn send(&mut self, body: Message) -> Result<(), StreamError> {
        self.codec.send(
            &mut self.pipe,
            Frame {
                request: self.request,
                body,
            },
        )?;
        self.sequence += 1;
        Ok(())
    }
    fn send_capture(
        &mut self,
        mut result: Capture,
        run: &mut Case,
        start: Instant,
        end: Instant,
    ) -> Result<(), StreamError> {
        match self.send(Message::Capture(result.clone())) {
            Err(StreamError::Refused(_)) => {
                result.outputs.clear();
                result.nonfinite = Some(0);
                result.refusal = Some("OutputTooLarge".into());
                self.send(Message::Capture(result.clone()))?;
            }
            r => r?,
        }
        run.record(start, end, &result);
        Ok(())
    }
    fn finish(&mut self, outcome: Outcome, reason: &str) -> Result<(), StreamError> {
        self.send(Message::Final(Final {
            attempt: Some(self.attempt),
            sequence: Some(self.sequence),
            outcome: Some(outcome as i32),
            outputs: vec![],
            reason: (outcome != Outcome::Complete).then(|| reason.to_owned()),
        }))
    }
    fn serve(&mut self, input: &mut impl Read, a: &Assignment) -> Result<(), StreamError> {
        let start = Instant::now();
        let mut loaded = None;
        let mut case = 0;
        let mut last = None;
        for sequence in 1u64.. {
            let frame = match self.codec.receive(input) {
                Ok(Some(f)) => f,
                Ok(None) => return self.finish(Outcome::Complete, ""),
                Err(StreamError::Refused(_)) => {
                    return self.finish(Outcome::Refused, "InvalidCall");
                }
                Err(_) => return self.finish(Outcome::Failed, "BrokenStream"),
            };
            self.request = frame.request;
            let Message::Call(c) = frame.body else {
                return self.finish(Outcome::Refused, "ExpectedCall");
            };
            if c.attempt() != self.attempt || c.sequence() != sequence {
                return self.finish(Outcome::Refused, "WrongAttemptOrSequence");
            }
            match c.kind() {
                CallKind::Load => {
                    if loaded.is_some() {
                        return self.finish(Outcome::Refused, "AlreadyLoaded");
                    }
                    match load(&c, a) {
                        Ok(pair) => loaded = Some(pair),
                        Err(reason) => return self.finish(Outcome::Refused, &reason),
                    }
                }
                CallKind::Run => {
                    let Some((id, design)) = &loaded else {
                        return self.finish(Outcome::Refused, "NotLoaded");
                    };
                    if c.repeats() == 0 {
                        return self.finish(Outcome::Refused, "ZeroRepeats");
                    }
                    if arithmetic().is_err() {
                        return self.finish(Outcome::Failed, "WrongArithmetic");
                    }
                    let args = match inputs(&c) {
                        Ok(v) => v,
                        Err(s) => return self.finish(Outcome::Refused, s),
                    };
                    let (p, slots) = match design.program(&args) {
                        Ok(v) => v,
                        Err(e) => return self.finish(Outcome::Refused, &reason(e)),
                    };
                    let mut run = Case::new(case, c.repeats());
                    for repeat in 0..c.repeats() {
                        let mut result = Capture {
                            attempt: c.attempt,
                            sequence: Some(self.sequence),
                            design: Some(id.as_bytes().to_vec()),
                            case: Some(case),
                            repeat: Some(repeat),
                            seed: c.seed,
                            nonfinite: Some(0),
                            ..Default::default()
                        };
                        let begin = Instant::now();
                        let answer = match assigned_budget(a, start) {
                            Ok(Some(budget)) => reference_with_budget(&p, &slots, budget),
                            Ok(None) => reference(&p, &slots),
                            Err(e) => Err(e),
                        };
                        let end = Instant::now();
                        result.refusal = match answer {
                            Ok(r) => capture(&mut result, r).err().map(String::from),
                            Err(Error::WrongArithmetic) => {
                                return self.finish(Outcome::Failed, "WrongArithmetic");
                            }
                            Err(e) => Some(reason(e)),
                        };
                        self.send_capture(result, &mut run, begin, end)?;
                    }
                    last = Some(run);
                    case += 1;
                }
                CallKind::Report => self.send(Message::Heartbeat(Heartbeat {
                    attempt: c.attempt,
                    sequence: Some(self.sequence),
                    used: vec![Charge {
                        meter: Some(Meter::WallNanoseconds as i32),
                        amount: Some(start.elapsed().as_nanos() as u64),
                    }],
                    report: last.take().and_then(Case::report),
                }))?,
                CallKind::Unload => loaded = None,
                CallKind::Stop => return self.finish(Outcome::Stopped, "Stopped"),
                _ => return self.finish(Outcome::Refused, "InvalidCall"),
            }
        }
        unreachable!()
    }
}
/// The interpreter runs a region inside the call that names it. A debug build
/// needs up to 1.25 MiB for the deepest nesting that the registry seals, which
/// is more than some systems give the first thread. This is over six times that.
const STACK: usize = 8 << 20;

fn main() -> Result<(), StreamError> {
    let worker = std::thread::Builder::new().stack_size(STACK).spawn(work)?;
    worker
        .join()
        .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
}
fn work() -> Result<(), StreamError> {
    let codec = Codec::new(MAX_BYTES, MAX_DEPTH, &[JOBS]).map_err(StreamError::Refused)?;
    let mut input = io::stdin().lock();
    let Some(Frame {
        request,
        body: Message::Assignment(a),
    }) = codec.receive(&mut input)?
    else {
        return Err(StreamError::Cut);
    };
    Sender {
        pipe: io::stdout().lock(),
        codec,
        request,
        attempt: a.attempt(),
        sequence: 1,
    }
    .serve(&mut input, &a)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn refusal_names_operation() {
        assert_eq!(
            reason(Error::Unsupported("sample".into())),
            "Unsupported(sample)"
        );
        assert_eq!(reason(Error::ShapeMismatch), "ShapeMismatch");
        assert_eq!(reason(Error::StartNotLegal(2)), "StartNotLegal(2)");
    }

    #[test]
    fn median_and_nearest_rank() {
        let of = |times: &[u64]| {
            middle_and_p95(times.iter().map(|&n| Duration::from_nanos(n)).collect())
        };
        assert_eq!(of(&[]), None);
        assert_eq!(of(&[7]), Some((14, 7)));
        assert_eq!(of(&[6, 3]), Some((9, 6)));
        assert_eq!(of(&[9, 1, 5]), Some((10, 9)));
        assert_eq!(of(&[5, 5, 1, 5]), Some((10, 5)));
        for (n, twice, rank) in [(20, 21, 19), (21, 22, 20), (120, 121, 114)] {
            assert_eq!(of(&(1..=n).rev().collect::<Vec<_>>()), Some((twice, rank)));
        }
    }

    #[test]
    fn an_overflow_omits_the_whole_report() {
        let mut run = Case::new(0, 2);
        let now = Instant::now();
        for count in [u64::MAX, 1] {
            run.record(
                now,
                now,
                &Capture {
                    nonfinite: Some(count),
                    ..Default::default()
                },
            );
        }
        assert!(run.report().is_none());
        for time in [
            Duration::from_nanos(u64::MAX),
            Duration::from_secs(u64::MAX),
        ] {
            let mut run = Case::new(0, 1);
            run.times = Some(vec![time]);
            run.wall = time;
            assert!(run.report().is_none());
        }
        let mut refused = Case::new(0, 1);
        refused.times = None;
        refused.wall = Duration::from_secs(u64::MAX);
        assert!(refused.report().is_none());
    }

    #[test]
    fn a_refusal_or_oversized_output_counts_as_sent() {
        for reason in ["ShapeMismatch", "OutputTooLarge"] {
            let mut sender = Sender {
                pipe: vec![],
                codec: Codec::new(256, MAX_DEPTH, &[JOBS]).unwrap(),
                request: RequestId::from_raw(5),
                attempt: 41,
                sequence: 1,
            };
            let mut run = Case::new(3, 3);
            let begin = Instant::now();
            for (repeat, count) in [(0, 2), (1, 0), (2, 1)] {
                let mut c = Capture {
                    attempt: Some(sender.attempt),
                    sequence: Some(sender.sequence),
                    design: Some(vec![1; 32]),
                    case: Some(3),
                    repeat: Some(repeat),
                    seed: Some(9),
                    nonfinite: Some(count),
                    ..Default::default()
                };
                if repeat == 1 {
                    if reason == "OutputTooLarge" {
                        c.outputs.push(Value {
                            name: Some("out.0".into()),
                            element: Some(ElementType::F64 as i32),
                            shape: vec![32],
                            words: Some(f64::INFINITY.to_le_bytes().repeat(32)),
                        });
                        c.nonfinite = Some(32);
                    } else {
                        c.refusal = Some(reason.into());
                    }
                }
                let start = begin + Duration::from_nanos(10 * u64::from(repeat));
                sender
                    .send_capture(c, &mut run, start, start + Duration::from_nanos(2))
                    .unwrap();
            }
            let mut bytes = sender.pipe.as_slice();
            let mut sum = 0;
            for repeat in 0..3 {
                let Message::Capture(c) = sender.codec.receive(&mut bytes).unwrap().unwrap().body
                else {
                    panic!()
                };
                assert_eq!(c.refusal.as_deref(), (repeat == 1).then_some(reason));
                assert_eq!(c.nonfinite(), [2, 0, 1][repeat]);
                sum += c.nonfinite();
            }
            assert!(bytes.is_empty());
            let r = run.report().unwrap();
            assert_eq!(
                (r.repeats, r.nonfinite, r.wall_ns),
                (Some(3), Some(sum), Some(22))
            );
            assert_eq!((r.median_half_ns, r.p95_ns), (None, None));
        }
    }
}
