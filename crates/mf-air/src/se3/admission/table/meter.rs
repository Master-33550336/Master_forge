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

fn add(cursor: &Cursor, value: &mut u64, n: u64, name: &'static str) -> Result<()> {
    if n > wire::limit_named(name) - *value {
        return Err(cursor.failure(name, limit()));
    }
    *value += n;
    Ok(())
}

impl Meter {
    pub(super) fn extra(&mut self, n: u64) -> Result<()> {
        add(&self.cursor, &mut self.operations, n, "rule_operations")
    }
    pub(super) fn visit(&mut self) -> Result<()> {
        add(&self.cursor, &mut self.visits, 1, "rule_visits")?;
        self.extra(1)
    }
    pub(super) fn hold(&mut self, bytes: u64) -> Result<()> {
        add(&self.cursor, &mut self.live, bytes, "rule_live_bytes")?;
        self.peak = self.peak.max(self.live);
        Ok(())
    }
    pub(super) fn initial(
        inputs: &[Type],
        outputs: &[Type],
        settings: &[Option<Setting>],
    ) -> Result<Self> {
        let mut m = Self::default();
        for (i, port) in inputs.iter().chain(outputs).enumerate() {
            m.cursor.start(RuleSite::Check("initial port"));
            m.cursor.enter(RuleSite::Member(i));
            let rank = match port {
                Type::Tensor(_, axes) => axes.len(),
                _ => 0,
            };
            m.hold(list_bytes(rank)?)?;
        }
        for (i, slot) in settings.iter().enumerate() {
            m.cursor.start(RuleSite::Check("initial setting"));
            m.cursor.enter(RuleSite::Member(i));
            let items = match slot {
                Some(Setting::Axes(xs)) => xs.len(),
                Some(Setting::Numbers(_, xs)) => xs.len(),
                _ => 0,
            };
            m.hold(list_bytes(items)?)?;
        }
        m.cursor.0.clear();
        Ok(m)
    }
}

fn list_bytes(len: usize) -> Result<u64> {
    (len as u64)
        .checked_mul(8)
        .and_then(|n| n.checked_add(8))
        .ok_or_else(limit)
}
impl Item {
    pub(super) fn bytes(&self) -> Result<u64> {
        match self {
            Digit(..) => Ok(16),
            List(xs) => xs
                .iter()
                .try_fold(8u64, |n, x| n.checked_add(x.bytes()?).ok_or_else(limit)),
            _ => Ok(8),
        }
    }
    pub(super) fn len(&self) -> u64 {
        match self {
            List(xs) => xs.len() as u64,
            _ => 0,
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
