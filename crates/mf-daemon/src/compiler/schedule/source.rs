//! Project the checked exchange onto the typed ports of its submission.
//! The table fixes the closure. Yield and operand references fix the row
//! order and sharing. A submitted index only locates the typed payload.
use super::{Block, Built};
use mf_air::se3::{self, Digest, Exchange, Input, Region, Tag};
use std::collections::BTreeMap;

pub(in crate::compiler) struct Source {
    pub(super) closure: Vec<Digest>,
    pub(super) regions: Vec<Region>,
}

// Only called on tuple/list fields of an already checked air-se/3 exchange.
// Admission, framing, field counts and digest widths are checked by mf-air.
fn fields(bytes: &[u8]) -> impl Iterator<Item = &[u8]> {
    let mut rest = &bytes[8..];
    std::iter::from_fn(move || {
        if rest.is_empty() {
            return None;
        }
        let n = u64::from_le_bytes(rest[..8].try_into().unwrap()) as usize;
        let (part, tail) = rest[8..].split_at(n);
        rest = tail;
        Some(part)
    })
}

fn field(bytes: &[u8], i: usize) -> &[u8] {
    fields(bytes).nth(i).expect("checked exchange field")
}

fn digest(bytes: &[u8]) -> Digest {
    bytes.try_into().expect("checked exchange digest")
}

const STRICT: Block = Block::Excluded("Resolve strict token dependencies before scalar lowering.");

struct Walk<'a> {
    exchange: &'a Exchange<'a>,
    submitted: &'a [Region],
    ids: BTreeMap<Digest, usize>,
    regions: Vec<Region>,
}

impl Walk<'_> {
    fn region(&mut self, index: usize, key: Digest, body: bool) -> Built<usize> {
        if let Some(&id) = self.ids.get(&key) {
            return Ok(id);
        }
        let typed = &self.submitted[index];
        let region = self
            .exchange
            .preimage(Tag::Region, key)
            .expect("checked region");
        let outputs = fields(field(region, 7));
        let mut stack = Vec::new();
        for (i, y) in outputs.enumerate() {
            let input = typed.yields.get(i).ok_or(STRICT)?.1;
            stack.push((input, digest(field(field(y, 1), 1)), false));
        }
        stack.reverse();
        let mut seen = BTreeMap::new();
        let mut numbers = vec![None; typed.rows.len()];
        let mut rows = Vec::new();
        while let Some((input, id, finish)) = stack.pop() {
            let Input::Result(i, _) = input else { continue };
            if let Some(&number) = seen.get(&id) {
                numbers[i] = Some(number);
                continue;
            }
            let node = self.exchange.preimage(Tag::Node, id).expect("checked row");
            let row = &typed.rows[i];
            if !finish {
                stack.push((input, id, true));
                let start = stack.len();
                for (j, r) in fields(field(node, 5)).enumerate() {
                    stack.push((
                        *row.inputs.get(j).ok_or(STRICT)?,
                        digest(field(r, 1)),
                        false,
                    ));
                }
                stack[start..].reverse();
                continue;
            }
            let mut retained = row.clone();
            for input in &mut retained.inputs {
                renumber(input, &numbers);
            }
            if !retained.children.is_empty() {
                if body || row.operation != "core.ctrl/scan@1" {
                    return Err(Block::Unsupported(row.operation.clone()));
                }
                let child = digest(field(field(node, 4), 0));
                retained.children[0] = self.region(row.children[0], child, true)?;
            }
            seen.insert(id, rows.len());
            numbers[i] = Some(rows.len());
            rows.push(retained);
        }
        let mut yields = typed.yields.clone();
        for (_, input) in &mut yields {
            renumber(input, &numbers);
        }
        let id = self.regions.len();
        self.ids.insert(key, id);
        self.regions.push(Region {
            parameters: typed.parameters.clone(),
            states: typed.states.clone(),
            scope: typed.scope.clone(),
            interface: typed.interface.clone(),
            starts: typed.starts.clone(),
            resets: typed.resets.clone(),
            rows,
            yields,
        });
        Ok(id)
    }
}

fn renumber(input: &mut Input, numbers: &[Option<usize>]) {
    if let Input::Result(i, _) = input {
        *i = numbers[*i].expect("operand visited before its user");
    }
}

impl Source {
    pub(in crate::compiler) fn project(
        design: &se3::Program,
        bytes: &[u8],
        exchange: &Exchange<'_>,
    ) -> Built<Self> {
        let mut walk = Walk {
            exchange,
            submitted: &design.regions,
            ids: BTreeMap::new(),
            regions: vec![],
        };
        walk.region(design.regions.len() - 1, *exchange.root(), false)?;
        // A source component is a meaning or region. Include definition
        // bodies and their transitive dependencies in exchange order.
        // Nodes and parameters are links within those regions.
        let closure = fields(field(bytes, 3))
            .filter(|entry| {
                let tag = u32::from_le_bytes(field(entry, 0)[..4].try_into().unwrap());
                tag == Tag::Meaning as u32 || tag == Tag::Region as u32
            })
            .map(|entry| digest(field(entry, 1)))
            .collect();
        Ok(Self {
            closure,
            regions: walk.regions,
        })
    }
}
