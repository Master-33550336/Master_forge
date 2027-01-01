//! Count typed payloads after unpacking and repacking each supplied fixture.
//! stdin: case NAME BASE_OR_DASH REGION_ID [ROOT], then TYPE ID HEX lines and end.
//! Identity comparisons here are physical only. This is not a semantic check.
mod attention {
    include!("../src/verify/obligations/air/attention.rs");
}
use mf_air::{AirBuilder, Dim, Kind, Op, registry};
use mf_platform::store::record::Archive;
use mf_types::{ObjectId, ObjectType};
use std::collections::{BTreeMap, BTreeSet};
use std::io::BufRead;
fn bytes(s: &str) -> Vec<u8> {
    if s == "-" {
        return vec![];
    }
    s.as_bytes()
        .chunks(2)
        .map(|x| u8::from_str_radix(std::str::from_utf8(x).unwrap(), 16).unwrap())
        .collect()
}
fn old(n: usize, edit: Option<(&str, usize)>) -> usize {
    let (b, root) = attention::stack(n, Dim::Var("T".into()));
    let Some((what, at)) = edit else {
        return b.encode_segment(root).unwrap().len();
    };
    let mut out = AirBuilder::new();
    let mut map = vec![];
    let mut adds = 0;
    for mut row in b.rows().iter().cloned() {
        for link in &mut row.links {
            *link = map[*link];
        }
        if let Kind::Op(op) = &mut row.kind
            && op.def.name == "add"
        {
            if adds == 2 * at {
                match what {
                    "replace" => op.def = registry::lookup("sub", 1).unwrap().clone(),
                    "insert" => {
                        row.links[1] = out.op(Op::builtin("neg", op.ty.clone(), 0), &[row.links[1]])
                    }
                    _ => panic!("unknown edit"),
                }
            }
            adds += 1;
        }
        map.push(out.push(row));
    }
    out.encode_segment(map[root]).unwrap().len()
}
fn main() {
    let mut sizes = BTreeMap::new();
    for n in [1, 4, 5, 6, 32, 128] {
        sizes.insert(format!("attention-{n}"), old(n, None));
        for edit in ["replace", "insert"] {
            for (place, at) in [("early", 0), ("middle", n / 2), ("last", n - 1)] {
                sizes.insert(
                    format!("attention-{n}-{edit}-{place}"),
                    old(n, Some((edit, at))),
                );
            }
        }
    }
    let mut cases = BTreeMap::<String, BTreeSet<ObjectId>>::new();
    println!("case\tobjects\tbytes\tpages\trow_pages\tchanged_pages\tchanged_bytes\tsegment_bytes");
    let mut lines = std::io::stdin().lock().lines();
    while let Some(line) = lines.next() {
        let line = line.unwrap();
        let mut header = line.split_whitespace();
        assert_eq!(header.next(), Some("case"));
        let name = header.next().unwrap();
        let base = header.next().unwrap();
        let root = ObjectId::from_bytes(bytes(header.next().unwrap()).try_into().unwrap());
        let mut a = Archive::new();
        loop {
            let l = lines.next().unwrap().unwrap();
            if l == "end" {
                break;
            }
            let mut f = l.split_whitespace();
            let kind = f.next().unwrap();
            let k = ObjectType::ALL
                .into_iter()
                .find(|k| k.name() == kind)
                .unwrap();
            let id = f.next().unwrap();
            assert_eq!(a.put(k, bytes(f.next().unwrap())).unwrap().to_hex(), id);
        }
        let objects = a
            .measure(root, 1 << 30)
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        let mut pages = 0;
        let mut rows = 0;
        let mut changed_pages = 0;
        let mut total = 0;
        let mut changed = 0;
        for (id, &(k, n)) in &objects {
            total += n;
            let page = matches!(
                k,
                ObjectType::AIR_ROWS
                    | ObjectType::AIR_PARAMETERS
                    | ObjectType::AIR_GAPS
                    | ObjectType::AIR_LIST
            );
            pages += usize::from(page);
            rows += usize::from(k == ObjectType::AIR_ROWS);
            if base == "-" || !cases[base].contains(id) {
                changed += n;
                changed_pages += usize::from(page);
            }
        }
        let old = sizes.get(name).map_or("-".to_owned(), usize::to_string);
        println!(
            "{name}\t{}\t{total}\t{pages}\t{rows}\t{changed_pages}\t{changed}\t{old}",
            objects.len()
        );
        assert!(
            cases
                .insert(name.to_owned(), objects.into_keys().collect())
                .is_none()
        );
    }
}
