//! Fixed-width binary32 lanes. Unroll channels, keep a single ordered
//! loop over time and give each channel a private scalar carry.
use super::{ScanError, ScanPlan, scan::Step};

const SUPPORT: &str = include_str!("../../../../schemas/contracts/rust/support.rs");
const SCHEMA: &str = include_str!("../../../../schemas/contracts/rust/digests.txt");

#[derive(Debug, PartialEq, Eq)]
pub struct RustPackage {
    pub source: String,
    pub support: &'static str,
}

impl RustPackage {
    pub const VERSION: &'static str = "rust-template@1";
    pub fn schema(&self) -> &'static str {
        SCHEMA
            .split_ascii_whitespace()
            .next()
            .expect("published digest")
    }
    pub fn files(&self) -> [(&'static str, &str); 2] {
        [("lib.rs", &self.source), ("support.rs", self.support)]
    }
}

pub(super) type Built<T> = Result<T, ScanError>;
pub(super) struct Writer {
    source: String,
    remaining: usize,
    next: usize,
}

impl Writer {
    pub fn new(params: &[&str], limit: usize) -> Built<Self> {
        let mut w = Self {
            source: String::new(),
            remaining: limit.checked_sub(SUPPORT.len()).ok_or(ScanError::Size)?,
            next: params.len(),
        };
        w.push("pub mod support;\npub fn entry<W: support::Words>(")?;
        for (i, param) in params.iter().enumerate() {
            if i != 0 {
                w.push(", ")?;
            }
            w.push(&format!("v{i}: {param}"))?;
        }
        w.push(") -> Result<(), support::Fault> {\n")?;
        Ok(w)
    }

    pub fn push(&mut self, text: &str) -> Built<()> {
        self.remaining = self
            .remaining
            .checked_sub(text.len())
            .ok_or(ScanError::Size)?;
        self.source
            .try_reserve(text.len())
            .map_err(|_| ScanError::Size)?;
        self.source.push_str(text);
        Ok(())
    }

    pub fn bind(&mut self, ty: &str, expr: String) -> Built<usize> {
        let v = self.next;
        self.push(&format!("let v{v}: {ty} = {expr};\n"))?;
        self.next += 1;
        Ok(v)
    }

    pub fn carry(&mut self, from: usize) -> Built<usize> {
        self.mutable("W::F32", from)
    }

    pub fn begin_loop(&mut self, count: usize) -> Built<usize> {
        let round = self.next;
        self.next += 1;
        self.push(&format!(
            "for v{round} in 0x0000000000000000..v{count} {{\n"
        ))?;
        Ok(round)
    }

    pub fn mutable(&mut self, ty: &str, from: usize) -> Built<usize> {
        let v = self.next;
        self.push(&format!("let mut v{v}: {ty} = v{from};\n"))?;
        self.next += 1;
        Ok(v)
    }

    pub fn index(&mut self, i: usize) -> Built<usize> {
        let n = i64::try_from(i).map_err(|_| ScanError::Size)?;
        self.bind("i64", format!("support::bits_i64(0x{n:016x})"))
    }

    pub fn word(&mut self, bits: u32) -> Built<usize> {
        self.bind("W::F32", format!("W::bits32(0x{bits:08x})"))
    }

    pub fn length(&mut self, arg: usize, size: usize) -> Built<()> {
        let expected = self.index(size)?;
        let got = self.bind("i64", format!("support::len(v{arg})?"))?;
        let ok = self.bind("bool", format!("support::eq(v{got}, v{expected})"))?;
        self.push(&format!(
            "support::need(v{ok}, support::Fault::ShapeMismatch)?;\n"
        ))
    }

    pub fn read(&mut self, arg: usize, at: usize) -> Built<usize> {
        self.bind("W::F32", format!("support::read(v{arg}, v{at})?"))
    }

    pub fn write(&mut self, arg: usize, at: usize, value: usize) -> Built<()> {
        self.push(&format!("support::write(v{arg}, v{at}, v{value})?;\n"))
    }

    pub fn binary(&mut self, op: &'static str, a: usize, b: usize) -> Built<usize> {
        self.bind("W::F32", format!("W::{op}32(v{a}, v{b})"))
    }

    pub fn finish(mut self) -> Built<RustPackage> {
        self.push("Ok(())\n}\n")?;
        Ok(RustPackage {
            source: self.source,
            support: SUPPORT,
        })
    }
}

fn bits(data: &[u8], channel: usize) -> Built<u32> {
    let start = channel.checked_mul(4).ok_or(ScanError::Size)?;
    let word = data
        .get(start..)
        .and_then(|r| r.first_chunk::<4>())
        .ok_or(ScanError::Size)?;
    Ok(u32::from_le_bytes(*word))
}

/// Contiguous input frames followed by the final carry and stacked output
/// drafts. Both drafts are unpublished until the whole entry succeeds.
pub fn rust(plan: &ScanPlan<'_>, limit: usize) -> Built<RustPackage> {
    let width = plan.width();
    let total = width.checked_mul(plan.rounds()).ok_or(ScanError::Size)?;
    let mut w = Writer::new(&["&[W::F32]", "&mut [W::F32]", "&mut [W::F32]"], limit)?;
    w.length(0, total)?;
    w.length(1, width)?;
    w.length(2, total)?;
    let count = w.index(plan.rounds())?;
    let stride = w.index(width)?;
    let mut lanes = Vec::new();
    for i in 0..width {
        let value = w.word(bits(plan.initial, i)?)?;
        lanes.push((w.index(i)?, w.carry(value)?));
    }
    let round = w.begin_loop(count)?;
    let frame = if plan.reverse && plan.rounds() > 0 {
        let last = w.index(plan.rounds() - 1)?;
        w.bind("i64", format!("support::sub(v{last}, v{round})?"))?
    } else {
        round
    };
    let start = w.bind("i64", format!("support::mul(v{frame}, v{stride})?"))?;
    for (i, &(index, carry)) in lanes.iter().enumerate() {
        let at = w.bind("i64", format!("support::add(v{start}, v{index})?"))?;
        let mut slots = vec![carry, w.read(0, at)?];
        for step in &plan.steps {
            slots.push(match *step {
                Step::Literal(words) => w.word(bits(words, i)?)?,
                Step::Binary(op, a, b) => w.binary(op, slots[a], slots[b])?,
            });
        }
        w.write(2, at, slots[plan.output])?;
        w.push(&format!("v{carry} = v{};\n", slots[plan.carry()]))?;
    }
    w.push("}\n")?;
    for (index, carry) in lanes {
        w.write(1, index, carry)?;
    }
    w.finish()
}
