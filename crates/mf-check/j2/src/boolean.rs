//! `bool@1`: a Boolean output equals its reference in every position.
//!
//! There is no margin, allowance, value range, mask or conversion.
use crate::{
    Local, snapshot,
    wire::{LIMIT, Map, Value as V, decode},
};
use std::collections::BTreeMap;

pub const CHECK: &str = "bool@1";
/// The only scope a decided receipt of this check can have.
pub const SCOPE: &str = "exact";
const LISTED: [&str; 2] = ["dtype", "shape"];

/// One evaluation with the identity of the evidence it was computed from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Evaluation {
    pub shared: String,
    pub own: String,
    pub outcome: Local,
    /// First differing position in row order, when the values decide.
    pub position: Option<usize>,
}

fn local(
    status: &'static str,
    reason: impl Into<String>,
    scope: &'static str,
    branch: &'static str,
) -> Local {
    Local {
        status,
        reason: reason.into(),
        scope,
        branch,
    }
}

fn invalid(name: &str, branch: &'static str) -> Local {
    local(
        "Inconclusive",
        format!("InvalidPolicy({name})"),
        "none",
        branch,
    )
}

/// The canonical tensor header of this declaration, up to the data frame.
fn declared(declaration: &V) -> Result<Vec<u8>, Local> {
    let V::Map(m) = declaration else {
        return Err(invalid("declaration", "d"));
    };
    if let Some(name) = m.keys().find(|k| !LISTED.contains(&k.as_str())) {
        return Err(invalid(name, "d"));
    }
    let dtype = V::Text("bool".into());
    if m.get("dtype") != Some(&dtype) {
        return Err(invalid("dtype", "d"));
    }
    match m.get("shape") {
        Some(shape @ V::List(dims))
            if dims
                .iter()
                .all(|d| matches!(d, V::Int(n) if *n >= 0.into())) =>
        {
            Ok([dtype.encode(), shape.encode()].concat())
        }
        _ => Err(invalid("shape", "d")),
    }
}

/// The values of a canonical tensor with exactly the declared type and shape.
/// A larger tensor than one evaluation may expand has none.
fn values<'a>(value: &V, encoded: &'a [u8], header: &[u8]) -> Option<&'a [u8]> {
    if !matches!(value, V::Tensor(_)) {
        return None;
    }
    // A tensor frame holds the type, the shape and then one frame of data.
    let data = encoded.get(9..)?.strip_prefix(header)?.get(9..)?;
    (data.len() <= LIMIT).then_some(data)
}

/// Judge one Boolean output from its independent documents.
pub fn evaluate(
    declaration: &[u8],
    records: &[&[u8]],
    reference: &[u8],
    candidate: &[u8],
) -> Evaluation {
    let read = |bytes: &[u8]| decode(bytes).unwrap_or(V::X);
    let mut declaration = read(declaration);
    if let V::Map(m) = &mut declaration {
        // Only null counts as absent, and only under a listed name.
        m.retain(|k, v| *v != V::Null || !LISTED.contains(&k.as_str()));
    }
    let mut unlisted = BTreeMap::<String, Vec<V>>::new();
    let mut not_a_map = vec![];
    for record in records {
        match read(record) {
            V::Map(m) => {
                for (name, value) in m {
                    unlisted.entry(name).or_default().push(value);
                }
            }
            other => not_a_map.push(other),
        }
    }
    let fault = if not_a_map.is_empty() {
        unlisted.keys().next().map(|name| invalid(name, "q"))
    } else {
        Some(invalid("record", "q"))
    };
    let unlisted: Map = unlisted
        .into_iter()
        .map(|(name, values)| (name, snapshot::copies(values)))
        .collect();

    let (reference, candidate) = (read(reference), read(candidate));
    let (r, y) = (reference.encode(), candidate.encode());
    let shared = snapshot::digest(
        Some("bool-shared@1"),
        &[
            ("candidate", &y),
            ("declaration", &declaration.encode()),
            ("not_a_map", &snapshot::copies(not_a_map).encode()),
            ("reference", &r),
            ("unlisted", &V::Map(unlisted).encode()),
        ],
    );
    let own = snapshot::digest(
        Some("bool-own@1"),
        &[("check", &V::Text(CHECK.into()).encode())],
    );
    let mut position = None;
    let outcome = (|| {
        let header = declared(&declaration)?;
        if let Some(fault) = fault {
            return Err(fault);
        }
        let r = values(&reference, &r, &header)
            .ok_or_else(|| local("Inconclusive", "ReferenceInvalid", "none", "r0"))?;
        let y = values(&candidate, &y, &header)
            .ok_or_else(|| local("Fail", "Structural(DTypeShapeMismatch)", "structural", "n"))?;
        if y.is_empty() {
            return Err(local("Inconclusive", "NoObservations", "none", "e0"));
        }
        position = r.iter().zip(y).position(|(a, b)| a != b);
        Ok(if position.is_none() {
            local("Pass", SCOPE, SCOPE, "T3")
        } else {
            local("Fail", SCOPE, SCOPE, "T4")
        })
    })()
    .unwrap_or_else(|stop| stop);
    Evaluation {
        shared,
        own,
        outcome,
        position,
    }
}

/// Write captured host Booleans as the canonical document of a Boolean output.
/// Zero becomes 00 and every other byte 01. Commit the raw bytes before this.
/// `None` unless there is exactly one byte for each element of the shape.
pub fn document(shape: &[usize], host: &[u8]) -> Option<Vec<u8>> {
    let count = if shape.contains(&0) {
        0
    } else {
        shape.iter().try_fold(1usize, |n, &d| n.checked_mul(d))?
    };
    if count != host.len() {
        return None;
    }
    let dims = V::List(shape.iter().map(|&d| V::Int(d.into())).collect());
    let data: Vec<u8> = host.iter().map(|&b| u8::from(b != 0)).collect();
    let body = [
        V::Text("bool".into()).encode(),
        dims.encode(),
        V::Bytes(data.into()).encode(),
    ]
    .concat();
    Some([&b"t"[..], &(body.len() as u64).to_be_bytes(), &body].concat())
}
