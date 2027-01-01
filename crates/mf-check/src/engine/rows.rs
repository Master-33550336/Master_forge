//! Row cuts of a large discrete output, and the record that proves them.
use super::*;
use j3::rows::{CutError, Kind, Whole};
use std::ops::Range;

/// Whole rows of one discrete output as its parts were captured. Name them
/// for an output that reads a tensor above the limit, under J3 only.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cuts {
    pub output: String,
    pub ranges: Vec<Range<usize>>,
}

/// Identity of a comparison policy as its run names it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PolicyBinding {
    pub id: String,
    pub version: u64,
    pub hash: [u8; 32],
}

/// The stored list of cuts of one entry. It stays outside the run key and
/// outside every receipt.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CutManifest {
    pub policy: PolicyBinding,
    pub run: [u8; 32],
    pub attempt: u64,
    pub output: String,
    /// Half-open rows, in order.
    pub ranges: Vec<Range<u64>>,
}

/// `OriginMissing(cut manifest)`. Receipts and their fold stay as they are.
/// The entry is not established and its use is held.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OriginMissing;

impl std::fmt::Display for OriginMissing {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(
            "OriginMissing(cut manifest). The stored list of cuts is not the one of this entry. Hold its use and capture the output again.",
        )
    }
}
impl std::error::Error for OriginMissing {}

impl CutManifest {
    /// The record that this entry must have. Take the identity from the run
    /// and the rows of every captured part, in original order.
    pub fn of(
        policy: PolicyBinding,
        run: [u8; 32],
        attempt: u64,
        output: impl Into<String>,
        rows: &[u64],
    ) -> Option<Self> {
        let mut from = 0u64;
        let ranges = (rows.iter().filter(|_| rows != [0]))
            .map(|&n| {
                let start = from;
                from = from.checked_add(n).filter(|_| n > 0)?;
                Some(start..from)
            })
            .collect::<Option<_>>()?;
        Some(Self {
            policy,
            run,
            attempt,
            output: output.into(),
            ranges,
        })
    }

    /// Compare all of a stored list with the one rebuilt from the capture.
    pub fn verify(&self, rebuilt: &Self) -> Result<(), OriginMissing> {
        if self == rebuilt {
            Ok(())
        } else {
            Err(OriginMissing)
        }
    }
}

pub(super) fn select<'a>(
    revision: Revision,
    policy: &Policy,
    cuts: &'a [Cuts],
) -> Result<BTreeMap<&'a str, &'a [Range<usize>]>, Diagnostic> {
    if revision < Revision::J3 && !cuts.is_empty() {
        return Err(refusal(
            25,
            "Only judge revision J3 decides a cut output. Choose the judge before the run.",
        ));
    }
    let mut all = BTreeMap::new();
    for c in cuts {
        let known = policy.discrete().any(|d| d.name == c.output);
        if !known || all.insert(c.output.as_str(), &c.ranges[..]).is_some() {
            return Err(refusal(
                26,
                "Give the row cuts of a discrete output of this policy, once for each output.",
            ));
        }
    }
    Ok(all)
}

/// `None` leaves the output to the uncut judge, which also decides under J3.
pub(super) fn decide(
    spec: &Discrete,
    reference: &[u8],
    candidate: &[u8],
    records: &[&[u8]],
    key: &gate::Key,
    cuts: Option<&[Range<usize>]>,
) -> Result<Option<(gate::Receipt, Option<usize>)>, Diagnostic> {
    let kind = Kind::parse(&[&spec.check]).expect("a check of the policy");
    let whole = Whole::new(kind, &spec.declaration, records, reference, candidate);
    let Some(ranges) = cuts else {
        if whole.oversized() {
            return Err(refusal(
                27,
                "A discrete check reads a tensor above 1048576 elements. Give the rows of every captured part.",
            ));
        }
        return Ok(None);
    };
    let e = whole.evaluate(ranges).map_err(|e| match e {
        CutError::Coverage => refusal(
            28,
            "The row cuts do not cover the output. Give every whole row once and in order.",
        ),
        CutError::Size => refusal(
            29,
            "A part still reads a tensor above 1048576 elements. Cut it into fewer rows.",
        ),
    })?;
    let (answer, at) = (&e.outcomes[0], e.deciding[0]);
    let mut index = None;
    let mut witness = Default::default();
    if answer.status == "Fail" {
        // Locate the failure in the part that decides, by the same replay
        // as for an uncut output.
        let none = 0..0;
        let part = whole.part(ranges.get(at).unwrap_or(&none));
        let records: Vec<_> = part.records.iter().map(Vec::as_slice).collect();
        let small = Discrete {
            declaration: part.declaration.clone(),
            ..spec.clone()
        };
        let (receipt, position) = discrete(&small, &part.reference, &part.candidate, &records, key);
        assert_eq!(
            (receipt.status.as_str(), receipt.reason.as_str()),
            (Some("Fail"), Some(&*answer.reason))
        );
        index = position.map(|i| part.first + i);
        witness = format!("{}:{}:{}", spec.name, e.shared, e.own[0].1).into();
    }
    Ok(Some((
        gate::Receipt {
            key: key.clone(),
            o: spec.name.clone(),
            check: spec.check.clone(),
            current: None,
            status: answer.status.into(),
            reason: answer.reason.clone().into(),
            scope: answer.scope.into(),
            witness_ref: witness,
            record: Some((e.shared, e.own)),
            binding: None,
        },
        index,
    )))
}
