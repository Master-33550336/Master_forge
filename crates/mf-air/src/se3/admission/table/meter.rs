//! Logical storage and work for one use of a non-primitive rule (§13.4).
//! These counts do not depend on the machine or Rust's allocation sizes.
use super::*;

#[derive(Default)]
pub(super) struct Meter {
    pub(super) cursor: Cursor,
    pub(super) arity_only: bool,
    pub(super) operations: u64,
    pub(super) visits: u64,
    pub(super) live: u64,
    pub(super) peak: u64,
}

fn add(cursor: &Cursor, value: &mut u64, n: u64, name: &'static str) -> Checked<()> {
    if n > wire::limit_named(name) - *value {
        return Err(cursor.limit(name));
    }
    *value += n;
    Ok(())
}

impl Meter {
    pub(super) fn extra(&mut self, n: u64) -> Checked<()> {
        add(&self.cursor, &mut self.operations, n, "rule_operations")
    }
    pub(super) fn visit(&mut self) -> Checked<()> {
        add(&self.cursor, &mut self.visits, 1, "rule_visits")?;
        self.extra(1)
    }
    pub(super) fn hold(&mut self, bytes: u64) -> Checked<()> {
        add(&self.cursor, &mut self.live, bytes, "rule_live_bytes")?;
        self.peak = self.peak.max(self.live);
        Ok(())
    }
    pub(super) fn initial(
        inputs: &[Type],
        outputs: &[Type],
        settings: &[Option<Setting>],
    ) -> Checked<Self> {
        let mut m = Self::default();
        for (i, port) in inputs.iter().chain(outputs).enumerate() {
            m.cursor.start(RuleSite::Check("initial port"));
            m.cursor.enter(RuleSite::Member(i));
            let rank = match port {
                Type::Tensor(_, axes) => axes.len(),
                _ => 0,
            };
            m.hold(list_bytes(rank, &m.cursor)?)?;
        }
        for (i, slot) in settings.iter().enumerate() {
            m.cursor.start(RuleSite::Check("initial setting"));
            m.cursor.enter(RuleSite::Member(i));
            let items = match slot {
                Some(Setting::Axes(xs)) => xs.len(),
                Some(Setting::Numbers(_, xs)) => xs.len(),
                _ => 0,
            };
            m.hold(list_bytes(items, &m.cursor)?)?;
        }
        m.cursor.clear();
        Ok(m)
    }
}

fn list_bytes(len: usize, cursor: &Cursor) -> Checked<u64> {
    (len as u64)
        .checked_mul(8)
        .and_then(|n| n.checked_add(8))
        .ok_or_else(|| cursor.limit("list bytes"))
}
impl Item {
    pub(super) fn bytes(&self, cursor: &Cursor) -> Checked<u64> {
        match self {
            Digit(..) => Ok(16),
            List(xs) | PartialList(xs) => xs.iter().try_fold(8u64, |n, x| {
                n.checked_add(x.bytes(cursor)?)
                    .ok_or_else(|| cursor.limit("list bytes"))
            }),
            Open | Term(..) | Bool(_) | NoValue | Entry(_) | Number(_) | Factors(_) => Ok(8),
        }
    }
    pub(super) fn len(&self) -> u64 {
        match self {
            List(xs) | PartialList(xs) => xs.len() as u64,
            Digit(..) | Open | Term(..) | Bool(_) | NoValue | Entry(_) | Number(_) | Factors(_) => {
                0
            }
        }
    }
    pub(super) fn pairs(&self, other: &Self) -> u64 {
        if self.len() == other.len() {
            self.len()
        } else {
            0
        }
    }
}
