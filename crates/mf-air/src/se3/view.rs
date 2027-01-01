//! The view is a search hint. It never supplies an ordered reference.
use super::*;
use boundary::list;
use exchange::{Key, key, links};
use std::collections::BTreeMap;
use wire::{field, items, tag};
struct View {
    digest: Digest,
    respects: bool,
}
fn digest(kind: &str, fields: &[&[u8]]) -> Digest {
    let mut parts = vec![schema().as_slice(), b"nan-canonical/1", b"nan-as-a-fact/1"];
    parts.extend_from_slice(fields);
    blake3::derive_key(&format!("w1 air-se/3 view {kind}"), &tuple(&parts))
}
fn reference(r: &[u8], views: &BTreeMap<Key, View>, use_view: bool) -> Vec<u8> {
    let id = key(r);
    if use_view && id.0 == Tag::Node {
        tuple(&[field(r, 0), &views[&id].digest, field(r, 2)])
    } else {
        r.to_vec()
    }
}
fn region(b: &[u8], views: &BTreeMap<Key, View>) -> View {
    let mut respects = true;
    let ys = items(field(b, 7))
        .map(|y| {
            let source = field(y, 1);
            let k = key(source);
            if k.0 == Tag::Node {
                respects &= views[&k].respects
            }
            tuple(&[field(y, 0), &reference(source, views, true)])
        })
        .collect::<Vec<_>>();
    let mut fields = items(b).skip(1).take(6).collect::<Vec<_>>();
    let results = list(&ys);
    fields.push(&results);
    View {
        digest: digest("region", &fields),
        respects,
    }
}
fn node(b: &[u8], m: &[u8], views: &BTreeMap<Key, View>) -> Result<View> {
    let children = items(field(b, 4))
        .map(|d| (Tag::Region, d.try_into().unwrap()))
        .collect::<Vec<_>>();
    let respects = tag(field(m, 9)) == 0 && children.iter().all(|c| views[c].respects);
    let ordered = !respects && matches!(tag(field(field(m, 8), 4)), 3 | 6);
    let ids = children
        .iter()
        .map(|c| if ordered { c.1 } else { views[c].digest }.to_vec())
        .collect::<Vec<_>>();
    let mut inputs = items(field(b, 5))
        .map(|r| reference(r, views, respects))
        .collect::<Vec<_>>();
    if respects {
        for pair in items(field(m, 11)) {
            let i = usize::from(field(pair, 0)[0]);
            let j = usize::from(field(pair, 1)[0]);
            if i >= j || j >= inputs.len() {
                return Err(error("DefinitionInvalid", "claim"));
            }
            if inputs[j] < inputs[i] {
                inputs.swap(i, j)
            }
        }
    }
    Ok(View {
        digest: digest(
            "node",
            &[
                field(b, 1),
                field(b, 2),
                field(b, 3),
                &list(&ids),
                &list(&inputs),
            ],
        ),
        respects: respects
            && items(field(b, 5)).all(|r| {
                let k = key(r);
                k.0 != Tag::Node || views[&k].respects
            }),
    })
}
impl Exchange<'_> {
    pub fn view(&self) -> Result<Digest> {
        let root = (Tag::Region, *self.root());
        let mut views = BTreeMap::new();
        let mut stack = vec![(root, false)];
        while let Some((k, finish)) = stack.pop() {
            if views.contains_key(&k) {
                continue;
            }
            let raw = self.entries[&k];
            if !finish {
                stack.push((k, true));
                links(k, raw, |id, _| {
                    if matches!(id.0, Tag::Node | Tag::Region) {
                        stack.push((id, false))
                    }
                    Ok(())
                })?;
                continue;
            }
            let v = if k.0 == Tag::Region {
                region(raw, &views)
            } else {
                let op = (Tag::Meaning, field(raw, 1).try_into().unwrap());
                node(raw, self.entries[&op], &views)?
            };
            views.insert(k, v);
        }
        Ok(views[&root].digest)
    }
}
