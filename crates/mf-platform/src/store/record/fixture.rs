//! Independent semantic identity calculation for the frozen examples.
//! Only built in the test target. This is not a program checker.
use super::*;
pub(in crate::store) struct AddFixture;
fn list<'a>(items: impl IntoIterator<Item = &'a Data>) -> Data {
    tuple(&items.into_iter().map(Vec::as_slice).collect::<Vec<_>>())
}
fn reference(l: Link, parameters: &[[u8; 32]], nodes: &[[u8; 32]]) -> Data {
    let (tag, digest, port) = match l {
        Link::Parameter(i) => (1, &parameters[i], 0),
        Link::Result(i, p) => (2, &nodes[i], p),
    };
    let mut kind = [0; 12];
    kind[0] = tag;
    tuple(&[&kind, digest, &(port as u64).to_le_bytes()])
}
impl Language for AddFixture {
    fn expansion_bytes(&self) -> usize {
        MAX_OBJECT
    }
    fn field(&self, kind: &str, b: &[u8]) -> Result<()> {
        let tuple_bytes = match kind {
            "type" | "channel" | "option(text(text))" | "role" => b.get(4..).ok_or(SHORT)?,
            "port" | "attributes" | "meaning" | "region_boundary" => b,
            _ => return Err(Error::Kind),
        };
        let members = fields(tuple_bytes).map_err(|e| {
            if e == Error::Malformed("surplus") {
                Error::Malformed("field length")
            } else {
                e
            }
        })?;
        let expected = match kind {
            "port" => 3,
            "attributes" => 2,
            "meaning" => 17,
            "region_boundary" => 6,
            _ => members.len(),
        };
        if members.len() != expected {
            return Err(SHORT);
        }
        Ok(())
    }
    fn verify(
        &self,
        region: &Region,
        meanings: &BTreeMap<ObjectId, Data>,
        children: &BTreeMap<ObjectId, Loaded>,
    ) -> Result<(SemDigest, Summary)> {
        let sd = fixed::<3>(&PROFILE.1)?[2];
        let p = region
            .parameters
            .iter()
            .enumerate()
            .map(|(i, port)| {
                blake3::derive_key(
                    "w1 air-se/3 parameter",
                    &tuple(&[sd, &(i as u64).to_le_bytes(), port]),
                )
            })
            .collect::<Vec<_>>();
        let mut nodes = Vec::new();
        let mut summary = Summary::default();
        for row in &region.rows {
            let meaning = &meanings[&row.meaning];
            // Only the frozen fixtures. Generic scalar bodies admit integer
            // overflow or division by zero. The roll body also checks an
            // index. The concrete f32 add, sub and mul chains cannot stop.
            let fields = fixed::<17>(meaning)?;
            summary.can_stop |= matches!(
                (fields[1], fields[2]),
                (b"core.scalar", b"add" | b"sub" | b"mul" | b"mod")
                    | (b"core.tensor", b"roll" | b"index")
            );
            let m = blake3::derive_key("w1 air-se/3 meaning", meaning);
            let kids = tuple(
                &row.children
                    .iter()
                    .map(|id| children[id].root.as_bytes().as_slice())
                    .collect::<Vec<_>>(),
            );
            for id in &row.children {
                summary.can_stop |= children[id].summary.can_stop;
                summary.nondeterministic |= children[id].summary.nondeterministic;
            }
            let inputs = row
                .inputs
                .iter()
                .map(|&l| reference(l, &p, &nodes))
                .collect::<Vec<_>>();
            nodes.push(blake3::derive_key(
                "w1 air-se/3 node",
                &tuple(&[
                    sd,
                    &m,
                    &list(&row.results),
                    &row.attributes,
                    &kids,
                    &list(&inputs),
                ]),
            ));
        }
        let [scope, states, starts, resets, interface, yields] = fixed(&region.boundary)?;
        let exits = fields(yields)?
            .into_iter()
            .zip(&region.exits)
            .map(|(port, &l)| tuple(&[port, &reference(l, &p, &nodes)]))
            .collect::<Vec<_>>();
        let root = blake3::derive_key(
            "w1 air-se/3 region",
            &tuple(&[
                sd,
                &list(&region.parameters),
                scope,
                states,
                starts,
                resets,
                interface,
                &list(&exits),
            ]),
        );
        Ok((SemDigest::from_bytes(root), summary))
    }
}
