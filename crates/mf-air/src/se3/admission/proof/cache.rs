//! An on-disk record is usable only while this reader can vouch for its
//! exact bytes. A new reader or a torn write therefore starts cold.
use super::*;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProofError {
    UndecidedWithinBudget {
        offset: usize,
    },
    Format {
        error: Error,
        passes_with_larger_budget: bool,
    },
}
impl std::fmt::Display for ProofError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UndecidedWithinBudget { offset } => {
                write!(f, "at byte {offset}: undecided within budget")
            }
            Self::Format {
                error,
                passes_with_larger_budget,
            } => {
                write!(f, "{error}")?;
                if *passes_with_larger_budget {
                    write!(f, " (passes with a larger budget)")?;
                }
                Ok(())
            }
        }
    }
}
impl std::error::Error for ProofError {}

#[derive(Clone)]
struct Outcome {
    events: u64,
    answer: Result<()>,
}
impl Outcome {
    fn bytes(&self, key: &Digest) -> Vec<u8> {
        let (name, reason) = self
            .answer
            .as_ref()
            .err()
            .map_or(("", ""), |e| (e.name, e.reason));
        // The file is verified against the same reader's in-memory answer.
        let place = self
            .answer
            .as_ref()
            .err()
            .map(|e| format!("{:?}", e.place))
            .unwrap_or_default();
        tuple(&[
            key,
            place.as_bytes(),
            &self.events.to_le_bytes(),
            name.as_bytes(),
            reason.as_bytes(),
            &(self.answer.as_ref().err().map_or(0, |e| e.offset) as u64).to_le_bytes(),
        ])
    }
}
#[derive(Default)]
pub struct ProofReader {
    budget: Option<u64>,
    folder: Option<PathBuf>,
    verified: BTreeMap<Digest, Outcome>,
    undecided: bool,
    larger: bool,
}

fn cache_key(m: &[u8], id: &Digest, version: &str, order: &str) -> Digest {
    let mut h = blake3::Hasher::new();
    h.update(&tuple(&[id, version.as_bytes(), order.as_bytes()]));
    h.update(m);
    *h.finalize().as_bytes()
}

impl ProofReader {
    /// The local limit applies separately to each definition.
    pub fn set_budget(&mut self, events: Option<u64>) {
        self.budget = events;
    }
    /// Use an existing, private temporary directory. File failures are misses.
    pub fn set_cache(&mut self, folder: Option<&Path>) {
        self.folder = folder.map(Path::to_owned);
        self.verified.clear();
    }
    fn lookup(&self, key: &Digest, path: &Path) -> Option<Outcome> {
        let record = self.verified.get(key)?;
        let bytes = record.bytes(key);
        let meta = path.symlink_metadata().ok()?;
        if !meta.is_file() || meta.len() != bytes.len() as u64 {
            return None;
        }
        let mut buffer = vec![0; bytes.len()];
        let mut f = std::fs::File::open(path).ok()?;
        f.read_exact(&mut buffer).ok()?;
        (buffer == bytes && f.read(&mut [0]).ok()? == 0).then(|| record.clone())
    }
    fn save(&mut self, key: Digest, path: &Path, record: Outcome) {
        if let Ok(mut file) = std::fs::File::create_new(path)
            && file.write_all(&record.bytes(&key)).is_ok()
        {
            self.verified.insert(key, record);
        }
    }
    pub(super) fn prove(&mut self, m: &[u8], p: &Plan) -> Result<()> {
        let official = wire::limit_named("proof_steps");
        let local = self.budget.unwrap_or(official);
        let key = cache_key(m, schema(), env!("CARGO_PKG_VERSION"), "cases/4");
        let path = self
            .folder
            .as_ref()
            .map(|d| d.join(blake3::Hash::from(key).to_hex().as_str()));
        let cached = path.as_ref().and_then(|path| self.lookup(&key, path));
        let outcome = if let Some(found) = cached {
            Some(found)
        } else {
            let mut meter = Meter {
                cap: local,
                used: 0,
            };
            let answer = match p.prove(&mut meter) {
                Ok(()) => Some(Ok(())),
                Err(Stop::Check(_, e)) => Some(Err(e.into())),
                Err(Stop::Exhausted(_)) => None,
                Err(Stop::Excluded) => unreachable!(),
            };
            answer.map(|answer| {
                let record = Outcome {
                    answer,
                    events: meter.used,
                };
                if let Some(path) = path {
                    self.save(key, &path, record.clone())
                }
                record
            })
        };
        self.verdict(outcome, official, local)
    }
    fn verdict(&mut self, outcome: Option<Outcome>, official: u64, local: u64) -> Result<()> {
        if let Some(record) = outcome
            && record.events <= local
        {
            if record.events <= official {
                return record.answer;
            }
            self.larger = record.answer.is_ok();
        } else {
            self.undecided = local < official;
        }
        Err(Cursor::exhausted().into())
    }
    fn read<T>(
        &mut self,
        f: impl FnOnce(&mut Self) -> Result<T>,
    ) -> std::result::Result<T, ProofError> {
        self.undecided = false;
        self.larger = false;
        f(self).map_err(|error| {
            if self.undecided {
                ProofError::UndecidedWithinBudget {
                    offset: error.offset,
                }
            } else {
                ProofError::Format {
                    error,
                    passes_with_larger_budget: self.larger,
                }
            }
        })
    }
    /// As for the ordinary reader, neither a note nor a cache entry grants rights.
    pub fn read_program<'a>(
        &mut self,
        bytes: &'a [u8],
        pins: &[Pin],
        rights: &Approvals,
    ) -> std::result::Result<Exchange<'a>, ProofError> {
        self.read(|reader| program_with_reader(bytes, pins, rights, reader))
    }
    pub fn read_regions(
        &mut self,
        bytes: &[u8],
        pins: &[Pin],
        rights: &Approvals,
    ) -> std::result::Result<BTreeMap<Digest, RegionSummary>, ProofError> {
        self.read(|reader| regions_with_reader(bytes, pins, rights, reader))
    }
}

#[cfg(test)]
pub(super) fn vector(
    c: &super::tests::vectors::Case,
    all: &super::tests::vectors::Cases,
) -> String {
    use super::tests::vectors::{answer, expr, get};
    use super::tests::{empty, plan};
    let mut r = ProofReader::default();
    let budget = get(c, "budget").parse().unwrap_or(4);
    let official = wire::limit_named("proof_steps");
    if c["test"] == "local continuation" {
        let outcome = match c["continuation"] {
            "success" => Some(Outcome {
                events: budget,
                answer: Ok(()),
            }),
            "failure" => Some(Outcome {
                events: budget,
                answer: Err(invalid()),
            }),
            "exhaustion" => None,
            _ => unreachable!(),
        };
        let a = r.verdict(outcome, official, budget);
        assert_eq!(r.larger, c["note"] != "null");
        return answer(a);
    }
    let subject = &all[c["subject"]];
    let sig = empty();
    let n = expr(subject["repeat"]);
    let mut p = plan(&sig);
    p.repeat = Some(&n);
    p.body = Some(1);
    let compute = |cap| {
        let mut meter = Meter { used: 0, cap };
        let answer = match p.arity(&mut meter) {
            Ok(()) => Ok(()),
            Err(Stop::Check(_, e)) => Err(e.into()),
            Err(Stop::Exhausted(_)) => return None,
            Err(Stop::Excluded) => panic!(),
        };
        assert_eq!(meter.used, subject["events"].parse::<u64>().unwrap());
        Some(Outcome {
            events: meter.used,
            answer,
        })
    };
    let outcome = if get(c, "cache") == "cold" {
        compute(budget)
    } else {
        let folder =
            std::env::temp_dir().join(format!("mf-vector-{}-{}", std::process::id(), c["id"]));
        std::fs::create_dir(&folder).unwrap();
        let path = folder.join("entry");
        let subject_bytes = subject["repeat"].as_bytes();
        let key = cache_key(subject_bytes, schema(), "reader", "order");
        r.save(key, &path, compute(official).unwrap());
        let lookup = match get(c, "change") {
            "M byte" => cache_key(b"other", schema(), "reader", "order"),
            "schema digest" => cache_key(subject_bytes, &[0; 32], "reader", "order"),
            "reader version" => cache_key(subject_bytes, schema(), "next", "order"),
            "traversal order" => cache_key(subject_bytes, schema(), "reader", "another"),
            "truncated" => {
                std::fs::write(&path, []).unwrap();
                key
            }
            "wrong answer" => {
                std::fs::write(
                    &path,
                    Outcome {
                        events: 4,
                        answer: Ok(()),
                    }
                    .bytes(&key),
                )
                .unwrap();
                key
            }
            "absent" => {
                std::fs::remove_file(&path).unwrap();
                key
            }
            "" => key,
            _ => unreachable!(),
        };
        let found = r.lookup(&lookup, &path);
        std::fs::remove_dir_all(folder).unwrap();
        assert_eq!(found.is_none(), c.contains_key("rebuild"));
        found.or_else(|| compute(budget))
    };
    let a = r.verdict(outcome, official, budget);
    if r.undecided {
        "undecided within budget".into()
    } else {
        answer(a)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn local_outcomes_never_override_the_format() {
        let mut r = ProofReader::default();
        for answer in [Ok(()), Err(invalid())] {
            let record = Some(Outcome {
                events: 4,
                answer: answer.clone(),
            });
            let small = r.read(|r| r.verdict(record.clone(), 4, 3));
            assert!(matches!(
                small,
                Err(ProofError::UndecidedWithinBudget { .. })
            ));
            assert_eq!(r.verdict(record.clone(), 4, 4), answer);
            let larger = r.read(|r| r.verdict(record, 3, 4));
            assert_eq!(
                larger,
                Err(ProofError::Format {
                    error: exhausted(),
                    passes_with_larger_budget: answer.is_ok()
                })
            );
        }
        assert_eq!(
            r.read(|r| r.verdict(None, 3, 4)),
            Err(ProofError::Format {
                error: exhausted(),
                passes_with_larger_budget: false
            })
        );
    }
    #[test]
    fn the_verified_subject_and_bytes_must_both_match() {
        let key = cache_key(b"M", schema(), "1", "order");
        let path = std::env::temp_dir().join(format!(
            "mf-proof-{}-{}",
            std::process::id(),
            blake3::Hash::from(key)
        ));
        let mut reader = ProofReader::default();
        let answer = Outcome {
            events: 4,
            answer: Err(count().site(RuleSite::Repeat)),
        };
        reader.save(key, &path, answer.clone());
        assert_eq!(reader.lookup(&key, &path).unwrap().answer, answer.answer);
        for other in [
            cache_key(b"N", schema(), "1", "order"),
            cache_key(b"M", &[0; 32], "1", "order"),
            cache_key(b"M", schema(), "2", "order"),
            cache_key(b"M", schema(), "1", "reverse"),
        ] {
            assert!(reader.lookup(&other, &path).is_none());
        }
        let mut other_place = answer.clone();
        other_place.answer = Err(count().site(RuleSite::EmitCount));
        std::fs::write(&path, other_place.bytes(&key)).unwrap();
        assert!(reader.lookup(&key, &path).is_none());
        let mut bytes = answer.bytes(&key);
        *bytes.last_mut().unwrap() ^= 1;
        std::fs::write(&path, &bytes).unwrap();
        assert!(reader.lookup(&key, &path).is_none());
        std::fs::write(&path, &bytes[..3]).unwrap();
        assert!(reader.lookup(&key, &path).is_none());
        std::fs::remove_file(&path).unwrap();
        assert!(reader.lookup(&key, &path).is_none());
    }

    #[test]
    fn cold_and_cached_runs_stop_on_the_same_event() {
        let folder = std::env::temp_dir().join(format!(
            "mf-proof-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&folder).unwrap();
        let mut reader = ProofReader::default();
        reader.set_cache(Some(&folder));
        for passes in [true, false] {
            let original = meaning("core.tensor/reshape@1").unwrap().bytes();
            let mut fields = items(original).collect::<Vec<_>>();
            let replacement = boundary::unit(if passes { 1 } else { 2 });
            fields[6] = &replacement;
            let m = tuple(&fields);
            let sig = decode::signature(field(&m, 4));
            let body = Some(if passes { 1 } else { 2 });
            let plan = Plan::new(&m, &sig, body, false).unwrap();
            let mut meter = Meter {
                cap: wire::limit_named("proof_steps"),
                used: 0,
            };
            let _ = plan.prove(&mut meter);
            for _ in 0..2 {
                reader.set_budget(Some(meter.used - 1));
                let stopped = reader.read(|r| r.prove(&m, &plan));
                assert!(matches!(
                    stopped,
                    Err(ProofError::UndecidedWithinBudget { .. })
                ));
                reader.set_budget(Some(meter.used));
                let answer = reader.read(|r| r.prove(&m, &plan));
                if passes {
                    answer.unwrap()
                } else {
                    assert_eq!(
                        answer,
                        Err(ProofError::Format {
                            error: count().site(RuleSite::Check("fixed yields")),
                            passes_with_larger_budget: false
                        })
                    );
                }
            }
        }
        assert_eq!(reader.verified.len(), 2);
        std::fs::remove_dir_all(folder).unwrap();
    }
}
