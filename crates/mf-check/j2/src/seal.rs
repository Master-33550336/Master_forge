//! The commitment of a group of continuous outputs, with the bytes of the
//! whole group encoded and hashed once. Every digest is the one of J1.
use crate::{
    continuous::{Checked, Issue, Observation, Outcome},
    gate::{Binding, CR, DEPS, Key, Receipt},
    wire::Value as V,
};
use sha2::{Digest, Sha256};

/// A group that no longer changes. Only this library makes its root.
pub struct Group {
    root: String,
}

fn typed(x: &V) -> bool {
    match x {
        V::List(a) => a.iter().all(typed),
        V::Map(_) | V::X | V::Tensor(_) => false,
        _ => true,
    }
}
fn digest(values: Vec<V>) -> String {
    hex::encode(Sha256::digest(V::List(values).encode()))
}

impl Group {
    pub fn new(context: &V, rows: &V) -> Checked<Self> {
        if !typed(context) || !typed(rows) {
            return Err(Issue::InvalidPolicy);
        }
        let domain = V::Text("co-observation@2".into());
        Ok(Self {
            root: digest(vec![domain, context.clone(), rows.clone()]),
        })
    }

    /// The binding of one output with its four pieces of evidence.
    pub fn seal(&self, output: &str, evidence: &V) -> Checked<Binding> {
        let V::List(slots) = evidence else {
            return Err(Issue::InvalidPolicy);
        };
        if slots.len() != CR.len() || !typed(evidence) {
            return Err(Issue::InvalidPolicy);
        }
        let hashes = (CR.iter().zip(DEPS).zip(slots))
            .map(|((&check, deps), slot)| {
                digest(vec![
                    V::Text("continuous@2".into()),
                    V::Text(self.root.clone()),
                    V::Text(output.into()),
                    V::Text(check.into()),
                    V::List(deps.iter().map(|&j| V::Int(j.into())).collect()),
                    slot.clone(),
                ])
            })
            .collect();
        Ok((self.root.clone(), hashes))
    }

    /// The receipts of one output. J1 puts the structure of its row before
    /// every local answer. They carry the binding of the whole group.
    pub fn emit(
        &self,
        row: &V,
        output: &str,
        evidence: &V,
        key: Key,
        locals: Vec<Outcome>,
    ) -> Checked<Vec<Receipt>> {
        let binding = self.seal(output, evidence)?;
        let alone = Observation {
            context: &V::Null,
            rows: &V::List(vec![row.clone()]),
            output,
            evidence,
            key,
        };
        let mut receipts = alone.emit(locals)?;
        for r in &mut receipts {
            r.binding = Some(binding.clone());
        }
        Ok(receipts)
    }
}
