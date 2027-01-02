//! The row producer: one decision for one whole output that is read in parts.
//!
//! Every part is a small document of its own, made of whole rows, and is
//! judged by the unchanged procedure. What belongs to the whole output is
//! settled before the cut: agreement of records, shapes, broadcasts and the
//! values of every allowance. A cut therefore never repairs a document.
//! The identity comes from the original documents, never from a part.
//! Callers supply documents and row ranges. There is no way to supply an
//! answer for a part.
use crate::{
    C, Checks, Document, Local, Plan, Registry, S, boolean,
    join::{LAYOUT, inconsistent, is_screen, join, stage},
    snapshot,
    tensor::{Tensor, elements, extent, fits, int},
    wire::{Map, Value as V, decode},
};
use std::{collections::BTreeMap, ops::Range};

/// What the producer decides: a check of the first library or `bool@1`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Discrete(Checks),
    Boolean,
}

impl Kind {
    pub fn parse(names: &[&str]) -> Option<Self> {
        if names == [boolean::CHECK] {
            return Some(Self::Boolean);
        }
        Checks::parse(names).map(Self::Discrete)
    }
    fn names(self) -> &'static [&'static str] {
        match self {
            Self::Boolean => &[boolean::CHECK],
            Self::Discrete(c) => c.names(),
        }
    }
    fn sampled(self) -> bool {
        self.names().iter().any(|p| [C, S].contains(p))
    }
    fn declares(self) -> &'static [&'static str] {
        match self {
            Self::Boolean => &["dtype", "shape"],
            Self::Discrete(_) => &["dtype", "shape", "domain"],
        }
    }
    /// Record names with a meaning for this check.
    fn reads(self, name: &str) -> bool {
        (self.sampled() && ["ref_probs", "ref_replay"].contains(&name))
            || self.names().iter().any(|&p| {
                match p {
                    "tokens" => &["input_tol", "margin"][..],
                    "argmax" => &["allowance_source", "allow", "ref_logits"],
                    "topk" => &["k", "ordered", "allowance_source", "allow", "ref_logits"],
                    C => &["allowance_source", "cdf_allow", "replay"],
                    S => &["alpha", "prob_allow", "counts_of", "counts"],
                    _ => &[],
                }
                .contains(&name)
            })
    }
}

/// One decided output. `deciding` names the part behind each answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Evaluation {
    pub shared: String,
    pub own: Vec<(String, String)>,
    pub outcomes: Vec<Local>,
    pub deciding: Vec<usize>,
}

/// The documents of some whole rows. `first` is the flat position of its
/// first element in the whole output.
pub struct Part {
    pub first: usize,
    pub declaration: Vec<u8>,
    pub records: Vec<Vec<u8>>,
    pub reference: Vec<u8>,
    pub candidate: Vec<u8>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CutError {
    /// The ranges are not ordered whole rows that cover the output once.
    Coverage,
    /// A part still reads a tensor above the size limit.
    Size,
}

/// How a tensor follows the rows of the output.
enum Field {
    /// The same for every part.
    Fixed(V),
    /// So many units of its first axis for each row.
    Rows(Tensor, usize),
}

/// One original output with everything its check reads.
pub struct Whole {
    kind: Kind,
    rows: usize,
    /// Elements of one row of the output.
    unit: usize,
    declaration: V,
    reference: Field,
    candidate: Field,
    /// Everything that no cut touches.
    records: Vec<V>,
    fields: Vec<(&'static str, Field)>,
    /// The counts must be those of the output itself.
    own_counts: Option<bool>,
    shared: String,
    own: Vec<(String, String)>,
    /// Elements of the largest tensor that the check reads.
    largest: usize,
    /// Most rows that one part may hold, whatever the values are.
    capacity: usize,
}

fn read(raw: &[u8]) -> V {
    decode(raw).unwrap_or(V::X)
}

/// Extents of a readable declaration.
fn dims(declaration: &V) -> Option<Vec<V>> {
    let V::Map(m) = declaration else { return None };
    let Some(V::List(dims)) = m.get("shape") else {
        return None;
    };
    dims.iter()
        .all(|d| matches!(d, V::Int(n) if *n >= 0.into()))
        .then(|| dims.clone())
}

/// The reading that the first library keeps of a replay record.
fn replay(v: V) -> V {
    let V::Map(mut m) = v else { return v };
    let listed = ["key", "path", "rng", "sampler", "backend"];
    m.retain(|k, v| *v != V::Null || !listed.contains(&k.as_str()));
    if let Some(t) = m.get("key").and_then(Tensor::open)
        && t.dtype == "uint32"
        && t.dims.len() == 1
        && fits(t.size())
    {
        let words = t.counts().map(|w| V::Int(w.unwrap_or_default().into()));
        m.insert("key".into(), V::List(words.collect()));
    }
    V::Map(m)
}

impl Whole {
    pub fn new(
        kind: Kind,
        declaration: &[u8],
        records: &[&[u8]],
        reference: &[u8],
        candidate: &[u8],
    ) -> Self {
        let mut declaration = read(declaration);
        if let V::Map(m) = &mut declaration {
            m.retain(|k, v| *v != V::Null || !kind.declares().contains(&k.as_str()));
        }
        let (reference, candidate) = (read(reference), read(candidate));
        let decoded: Vec<_> = records.iter().map(|r| read(r)).collect();
        let (shared, own) = identity(
            kind,
            &declaration,
            records,
            &decoded,
            &reference,
            &candidate,
        );

        let fields = decoded.iter().filter_map(|r| match r {
            V::Map(m) => Some(m.values()),
            _ => None,
        });
        let shape = dims(&declaration);
        // A side without the declared layout is answered by its layout alone.
        // Nothing reads its values, so its size asks for no cut.
        let sides = [&reference, &candidate].map(|v| laid_out(&declaration, shape.as_deref(), v));
        let tensors: Vec<_> = (fields.flatten().filter_map(Tensor::open))
            .chain(sides.into_iter().flatten())
            .collect();
        let largest = tensors.iter().map(Tensor::size).max().unwrap_or(0);
        let rows = shape.as_deref().and_then(<[V]>::first).map_or(1, extent);
        let unit = shape.as_deref().map_or(1, |d| match d {
            [] => 1,
            [_, rest @ ..] => elements(rest),
        });
        let capacity = (tensors.iter())
            .filter_map(|t| {
                // Elements that follow one row of the output, if any do.
                let row = match extent(t.dims.first()?) {
                    0 => return None,
                    n if n == rows => t.size() / n,
                    n if kind.sampled() && n == rows.saturating_mul(unit) => t.size() / n * unit,
                    _ => return None,
                };
                (row > 0 && fits(row)).then(|| crate::wire::LIMIT / row)
            })
            .min()
            .unwrap_or(usize::MAX);
        let mut whole = Self {
            kind,
            rows,
            unit,
            reference: side(&declaration, shape.as_deref(), &reference),
            candidate: side(&declaration, shape.as_deref(), &candidate),
            declaration,
            records: decoded,
            fields: vec![],
            own_counts: None,
            shared,
            own,
            largest,
            capacity,
        };
        match kind {
            Kind::Boolean => (),
            Kind::Discrete(Checks::Tokens) => whole.tokens(shape.as_deref()),
            Kind::Discrete(Checks::Argmax | Checks::TopK) => whole.select(),
            Kind::Discrete(_) => whole.sampled(),
        }
        whole
    }

    /// Take a field out of the records. Copies that differ are no evidence,
    /// also when the difference lies in the rows of one part only. Scalars
    /// stay where they are, since no cut touches them.
    fn take(&mut self, name: &'static str) -> Option<V> {
        let mut all: Vec<V> = vec![];
        for r in &self.records {
            if let V::Map(m) = r
                && let Some(v) = m.get(name)
                && *v != V::Null
                && !all.contains(v)
            {
                all.push(v.clone());
            }
        }
        let scalar = |v: &V| match v {
            V::Int(_) | V::Ratio(_) => true,
            V::Tensor(_) => Tensor::open(v).is_some_and(|t| t.dims.is_empty()),
            _ => false,
        };
        if all.is_empty() || (name == "allow" && all.iter().all(scalar)) {
            return None;
        }
        for r in &mut self.records {
            if let V::Map(m) = r {
                m.remove(name);
            }
        }
        Some(if all.len() == 1 { all.remove(0) } else { V::X })
    }

    fn fixed(&mut self, name: &'static str, value: V) {
        self.fields.push((name, Field::Fixed(value)));
    }

    fn tokens(&mut self, shape: Option<&[V]>) {
        let Some(margin) = self.take("margin") else {
            return;
        };
        let field = Tensor::open(&margin)
            .filter(|t| shape == Some(&t.dims) && t.sound(true))
            .map_or(Field::Fixed(V::X), |t| by_row(&margin, t, 1));
        self.fields.push(("margin", field));
    }

    fn select(&mut self) {
        let (allow, scores) = (self.take("allow"), self.take("ref_logits"));
        // One row that does not fit keeps the refusal of the whole judge.
        let scores = scores.map(|v| {
            Tensor::open(&v)
                .filter(|t| t.dims.len() == 2 && t.sound(false))
                .filter(|t| extent(&t.dims[0]) == 0 || fits(extent(&t.dims[1])))
        });
        let table = match &scores {
            Some(Some(t)) => t.dims.clone(),
            _ => vec![],
        };
        let matched = table.first().is_some_and(|b| extent(b) == self.rows);
        if let Some(v) = allow {
            let field = match Tensor::open(&v).filter(|t| t.sound(true)) {
                None => Field::Fixed(V::X),
                Some(t) => {
                    let broadcast = t.dims.len() <= 2
                        && (t.dims.iter().rev().zip(table.iter().rev()))
                            .all(|(a, n)| *a == int(1) || a == n);
                    let sliced = broadcast && t.dims.len() == 2 && t.dims[0] != int(1);
                    // A tensor without values fits, however wide it is.
                    let indivisible = if sliced && t.size() > 0 {
                        elements(&t.dims[1..])
                    } else {
                        t.size()
                    };
                    if !fits(indivisible) {
                        Field::Fixed(V::X)
                    } else if table.is_empty() || broadcast && !matched {
                        Field::Fixed(t.zeros(&[int(1)]))
                    } else if !broadcast {
                        // Sound values in a shape that no table can take.
                        Field::Fixed(t.zeros(&[int(1), int(1), int(1)]))
                    } else if sliced {
                        Field::Rows(t, 1)
                    } else {
                        Field::Fixed(v)
                    }
                }
            };
            self.fields.push(("allow", field));
        }
        match scores {
            None => (),
            Some(None) => self.fixed("ref_logits", V::X),
            Some(Some(t)) if matched => self.fields.push(("ref_logits", Field::Rows(t, 1))),
            Some(Some(t)) => {
                // Another number of rows than the output. No part may agree.
                let other = usize::from(self.rows == 0);
                let zeros = t.zeros(&[int(other), t.dims[1].clone()]);
                self.fixed("ref_logits", zeros);
            }
        }
    }

    fn sampled(&mut self) {
        let n = self.rows.saturating_mul(self.unit);
        let mut shared_row = true;
        if let Some(v) = self.take("ref_probs") {
            let field = match Tensor::open(&v) {
                Some(t) if t.dims.len() == 2 && t.dims[0] != int(1) => {
                    shared_row = false;
                    if extent(&t.dims[0]) == n {
                        by_row(&v, t, self.unit)
                    } else {
                        Field::Fixed(V::X)
                    }
                }
                Some(t) if fits(t.size()) => Field::Fixed(v),
                _ => Field::Fixed(V::X),
            };
            self.fields.push(("ref_probs", field));
        }
        if !self.kind.names().iter().any(|p| is_screen(p)) {
            return;
        }
        let counts = self.take("counts");
        let table = counts.as_ref().and_then(Tensor::open);
        if counts.is_some() {
            // Counts belong to one distribution, never to a table of several.
            let usable = shared_row && table.as_ref().is_some_and(|t| fits(t.size()));
            self.fixed("counts", counts.filter(|_| usable).unwrap_or(V::X));
        }
        if let Some(v) = self.take("counts_of") {
            let whole = v == V::Text("output".into());
            if whole {
                // Compared once, over all tokens. No part has these counts.
                self.own_counts = Some(table.is_some_and(|t| self.consistent(&t)));
            }
            let kind = if whole { V::Text("separate".into()) } else { v };
            self.fixed("counts_of", kind);
        }
    }

    fn consistent(&self, counts: &Tensor) -> bool {
        let scalar;
        let ids = match &self.candidate {
            Field::Rows(t, _) => t,
            Field::Fixed(v) => {
                scalar = Tensor::open(v);
                let Some(t) = &scalar else { return false };
                t
            }
        };
        let mut bins = vec![0u64; counts.size()];
        for id in ids.counts().flatten() {
            if let Some(n) = usize::try_from(id).ok().and_then(|i| bins.get_mut(i)) {
                *n += 1;
            }
        }
        let total: u128 = counts.counts().flatten().map(u128::from).sum();
        total == ids.size() as u128 && counts.counts().eq(bins.into_iter().map(Some))
    }

    /// The check reads a tensor that the uncut judge refuses for its size.
    pub fn oversized(&self) -> bool {
        self.largest > crate::wire::LIMIT
    }

    pub fn rows(&self) -> usize {
        self.rows
    }

    /// The fewest legal parts. An output without rows has none.
    pub fn cuts(&self) -> Vec<Range<usize>> {
        let most = self.capacity.max(1);
        (0..self.rows.div_ceil(most))
            .map(|i| i * most..(i * most).saturating_add(most).min(self.rows))
            .collect()
    }

    /// Whole rows, in order, each exactly once, in parts that fit.
    fn covers(&self, cuts: &[Range<usize>]) -> Result<(), CutError> {
        let mut next = 0;
        for r in cuts {
            if r.start != next || r.end <= r.start {
                return Err(CutError::Coverage);
            }
            next = r.end;
        }
        if next != self.rows {
            return Err(CutError::Coverage);
        }
        if cuts.iter().any(|r| r.len() > self.capacity) {
            return Err(CutError::Size);
        }
        Ok(())
    }

    pub fn part(&self, rows: &Range<usize>) -> Part {
        let cut = |f: &Field| match f {
            Field::Fixed(v) => v.clone(),
            Field::Rows(t, units) => t.slice(rows.start * units, rows.end * units),
        };
        let mut declaration = self.declaration.clone();
        if let V::Map(m) = &mut declaration
            && let Some(V::List(dims)) = m.get_mut("shape")
            && let Some(first @ V::Int(_)) = dims.first_mut()
            && extent(first) == self.rows
        {
            *first = int(rows.len());
        }
        let mut records: Vec<_> = self.records.iter().map(V::encode).collect();
        if !self.fields.is_empty() {
            let fields: Map = (self.fields.iter())
                .map(|(name, f)| ((*name).into(), cut(f)))
                .collect();
            records.push(V::Map(fields).encode());
        }
        Part {
            first: rows.start.saturating_mul(self.unit),
            declaration: declaration.encode(),
            records,
            reference: cut(&self.reference).encode(),
            candidate: cut(&self.candidate).encode(),
        }
    }

    /// Judge every part and join their facts once. An output without rows is
    /// still judged, as one part that is empty.
    pub fn evaluate(&self, cuts: &[Range<usize>]) -> Result<Evaluation, CutError> {
        self.covers(cuts)?;
        let parts: Vec<Vec<Local>> = if cuts.is_empty() {
            vec![self.judge(&self.part(&(0..0)))]
        } else {
            cuts.iter().map(|r| self.judge(&self.part(r))).collect()
        };
        let sampled = self.kind.sampled();
        let (outcomes, deciding) = (self.kind.names().iter().enumerate())
            .map(|(i, check)| {
                let answers: Vec<_> = parts.iter().map(|p| p[i].clone()).collect();
                let (answer, at) = join(sampled, &answers);
                if is_screen(check)
                    && self.own_counts == Some(false)
                    && stage(sampled, &answer) > LAYOUT
                {
                    return (inconsistent(), 0);
                }
                (answer, at)
            })
            .unzip();
        Ok(Evaluation {
            shared: self.shared.clone(),
            own: self.own.clone(),
            outcomes,
            deciding,
        })
    }

    fn judge(&self, part: &Part) -> Vec<Local> {
        let records: Vec<_> = part.records.iter().map(Vec::as_slice).collect();
        match self.kind {
            Kind::Boolean => vec![
                boolean::evaluate(
                    &part.declaration,
                    &records,
                    &part.reference,
                    &part.candidate,
                )
                .outcome,
            ],
            Kind::Discrete(checks) => {
                let plan = Plan::new(checks, &records, Registry::Production);
                let reference = Document::new(&part.reference);
                plan.bind(&Document::new(&part.declaration), &reference)
                    .evaluate(&Document::new(&part.candidate))
                    .outcomes
            }
        }
    }
}

/// A tensor that follows the rows, unless one row alone is above the limit.
/// Then it stays unreadable, as it is for the whole judge.
fn by_row(value: &V, t: Tensor, units: usize) -> Field {
    let [_, rest @ ..] = &t.dims[..] else {
        return Field::Fixed(value.clone());
    };
    if t.size() > 0 && !fits(elements(rest).saturating_mul(units)) {
        Field::Fixed(V::X)
    } else {
        Field::Rows(t, units)
    }
}

/// Reference or candidate with exactly the declared type and shape.
fn laid_out(declaration: &V, shape: Option<&[V]>, value: &V) -> Option<Tensor> {
    let V::Map(m) = declaration else { return None };
    Tensor::open(value)
        .filter(|t| Some(&V::Text(t.dtype.clone())) == m.get("dtype") && shape == Some(&t.dims))
}

fn side(declaration: &V, shape: Option<&[V]>, value: &V) -> Field {
    laid_out(declaration, shape, value).map_or(Field::Fixed(V::X), |t| by_row(value, t, 1))
}

/// Both halves of the evidence identity, from the original documents.
fn identity(
    kind: Kind,
    declaration: &V,
    raw: &[&[u8]],
    records: &[V],
    reference: &V,
    candidate: &V,
) -> (String, Vec<(String, String)>) {
    let mut unlisted = BTreeMap::<String, Vec<V>>::new();
    let mut common = BTreeMap::<&str, Vec<V>>::new();
    let mut not_a_map = vec![];
    for r in records {
        let V::Map(m) = r else {
            not_a_map.push(r.clone());
            continue;
        };
        for (name, v) in m {
            if !kind.reads(name) {
                unlisted.entry(name.clone()).or_default().push(v.clone());
            } else if *v != V::Null {
                match name.as_str() {
                    "ref_probs" => common.entry("ref_probs").or_default().push(v.clone()),
                    "ref_replay" => common
                        .entry("ref_replay")
                        .or_default()
                        .push(replay(v.clone())),
                    _ => (),
                }
            }
        }
    }
    let unlisted = unlisted
        .into_iter()
        .map(|(k, v)| (k, snapshot::copies(v)))
        .collect();
    let mut entries = vec![
        ("candidate", candidate.encode()),
        ("declaration", declaration.encode()),
        ("not_a_map", snapshot::copies(not_a_map).encode()),
    ];
    if kind.sampled() {
        for name in ["ref_probs", "ref_replay"] {
            let all = common.remove(name).unwrap_or_default();
            entries.push((name, snapshot::copies(all).encode()));
        }
    }
    entries.push(("reference", reference.encode()));
    entries.push(("unlisted", V::Map(unlisted).encode()));
    let entries: Vec<_> = entries.iter().map(|(k, v)| (*k, v.as_slice())).collect();
    match kind {
        Kind::Boolean => {
            let none = boolean::evaluate(&[], &[], &[], &[]);
            let own = vec![(boolean::CHECK.into(), none.own)];
            (snapshot::digest(Some("bool-shared@1"), &entries), own)
        }
        Kind::Discrete(checks) => {
            // The first library reads the records of each check. Without a
            // declaration it judges nothing.
            let plan = Plan::new(checks, raw, Registry::Production);
            let none = Document::new(&[]);
            let own = (plan.bind(&none, &none).evaluate(&none).own.iter())
                .map(|(p, h)| (p.to_string(), h.clone()))
                .collect();
            (snapshot::digest(None, &entries), own)
        }
    }
}
