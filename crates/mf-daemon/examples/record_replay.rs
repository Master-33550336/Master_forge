//! Rebuild stored conformance fixtures through the pinned AIR reader.
//! Input from tools/air-replay/regions.py. The supplied exchange is the
//! independent encoding, including the context of generic child regions.
use mf_air::se3::{self, Approvals, Codec, Digest, Exchange, Pin, Record, Tag, Value};
use mf_platform::store::record::{Archive, Error, Language, Link, Loaded, Region, Summary, Uses};
use mf_types::{ObjectId, ObjectType, SemDigest};
use std::{
    cell::{OnceCell, RefCell},
    collections::BTreeMap,
    io,
};

type Data = Vec<u8>;
type Result<T> = std::result::Result<T, Error>;
fn air(e: se3::Error) -> Error {
    Error::Language(format!("{}/{}", e.name, e.reason))
}
fn bytes(s: &str) -> Data {
    let s = s.strip_prefix("0x").unwrap_or(s);
    assert!(s.len().is_multiple_of(2));
    s.as_bytes()
        .chunks_exact(2)
        .map(|x| u8::from_str_radix(std::str::from_utf8(x).unwrap(), 16).unwrap())
        .collect()
}
fn id(s: &str) -> ObjectId {
    ObjectId::from_bytes(bytes(s).try_into().unwrap())
}
fn tuple<T: AsRef<[u8]>>(parts: &[T]) -> Data {
    let mut out = (parts.len() as u64).to_le_bytes().to_vec();
    for part in parts {
        let b = part.as_ref();
        out.extend((b.len() as u64).to_le_bytes());
        out.extend(b);
    }
    out
}
// Only called on fields already validated by Value::read.
fn fields(mut b: &[u8]) -> Vec<&[u8]> {
    fn length(src: &mut &[u8]) -> usize {
        let (n, rest) = src.split_at(8);
        *src = rest;
        usize::try_from(u64::from_le_bytes(n.try_into().unwrap())).unwrap()
    }
    let parts = (0..length(&mut b))
        .map(|_| {
            let n = length(&mut b);
            let (field, rest) = b.split_at(n);
            b = rest;
            field
        })
        .collect();
    assert!(b.is_empty());
    parts
}
fn reference(link: Link, parameters: &[Digest], nodes: &[Digest]) -> Data {
    let (tag, digest, port) = match link {
        Link::Parameter(i) => (1, &parameters[i], 0),
        Link::Result(i, p) => (2, &nodes[i], p),
    };
    let mut kind = [0; 12];
    kind[0] = tag;
    tuple(&[kind.as_slice(), digest, &(port as u64).to_le_bytes()])
}

struct Reader<'a> {
    original: Exchange<'a>,
    context: &'a [u8],
    records: RefCell<Vec<Record>>,
    summaries: OnceCell<BTreeMap<Digest, se3::RegionSummary>>,
    pin: Pin,
}

impl Reader<'_> {
    fn add(&self, tag: Tag, parts: &[&[u8]]) -> Result<Digest> {
        let record = Record::encode(tag, parts).map_err(air)?;
        let key = *record.digest();
        // An unused parameter is declared in R but has no entry of its own.
        let expected = self.original.preimage(tag, key);
        if tag != Tag::Parameter || expected.is_some() {
            assert_eq!(expected, Some(record.bytes()));
        }
        self.records.borrow_mut().push(record);
        Ok(key)
    }
    fn summary(&self, key: Digest) -> Result<Summary> {
        // A generic body needs its enclosing program. Defer even the first
        // language check until the store has checked the tree and links.
        if self.summaries.get().is_none() {
            let checked =
                se3::read_regions(self.context, &[self.pin], &Approvals::default()).map_err(air)?;
            self.summaries.set(checked).unwrap();
        }
        let s = self.summaries.get().unwrap()[&key];
        Ok(Summary {
            can_stop: s.can_stop,
            nondeterministic: s.nondeterministic,
        })
    }
}
impl Language for Reader<'_> {
    fn expansion_bytes(&self) -> usize {
        1 << 26
    }
    fn field(&self, kind: &str, b: &[u8]) -> Result<()> {
        assert_eq!(Value::read(kind, b).map_err(air)?.encode(), b);
        Ok(())
    }
    fn verify(
        &self,
        region: &Region,
        meanings: &BTreeMap<ObjectId, Data>,
        children: &BTreeMap<ObjectId, Loaded>,
    ) -> Result<(SemDigest, Summary)> {
        let mut parameters = vec![];
        for (i, port) in region.parameters.iter().enumerate() {
            parameters.push(self.add(Tag::Parameter, &[&(i as u64).to_le_bytes(), port])?);
        }
        let mut nodes = vec![];
        let mut operations = BTreeMap::new();
        for row in &region.rows {
            let m = &meanings[&row.meaning];
            if let std::collections::btree_map::Entry::Vacant(slot) = operations.entry(row.meaning)
            {
                let meaning = fields(m);
                assert_eq!(meaning[0], se3::schema());
                slot.insert(self.add(Tag::Meaning, &meaning[1..])?);
            }
            let kids = row
                .children
                .iter()
                .map(|id| children[id].root.as_bytes())
                .collect::<Vec<_>>();
            let inputs = row
                .inputs
                .iter()
                .map(|&l| reference(l, &parameters, &nodes))
                .collect::<Vec<_>>();
            nodes.push(self.add(
                Tag::Node,
                &[
                    &operations[&row.meaning],
                    &tuple(&row.results),
                    &row.attributes,
                    &tuple(&kids),
                    &tuple(&inputs),
                ],
            )?);
        }
        let boundary = fields(&region.boundary);
        let ports = fields(boundary[5]);
        assert_eq!(ports.len(), region.exits.len());
        let exits = ports
            .into_iter()
            .zip(&region.exits)
            .map(|(port, &l)| tuple(&[port, &reference(l, &parameters, &nodes)]))
            .collect::<Vec<_>>();
        let p = tuple(&region.parameters);
        let y = tuple(&exits);
        let mut parts = vec![p.as_slice()];
        parts.extend_from_slice(&boundary[..5]);
        parts.push(&y);
        let key = self.add(Tag::Region, &parts)?;
        Ok((SemDigest::from_bytes(key), self.summary(key)?))
    }
}

fn check(
    mut a: Archive,
    head: ObjectId,
    root: SemDigest,
    data: &[u8],
    program: bool,
    context: Option<&[u8]>,
    uses: &mut Uses,
) -> Result<()> {
    let pin = Pin::new(se3::PROFILE, Some(*se3::schema()), Codec::Se3).unwrap();
    let reader = Reader {
        original: se3::inspect(data).unwrap(),
        context: context.unwrap_or(data),
        records: RefCell::default(),
        summaries: OnceCell::new(),
        pin,
    };
    assert_eq!(reader.original.root(), root.as_bytes());
    let loaded = a.unpack(head, uses, &reader)?;
    assert_eq!(loaded.root.as_bytes(), root.as_bytes());
    assert!(loaded.uses.validate(&loaded.region));
    let records = reader.records.into_inner();
    let encoded = se3::assemble(*loaded.root.as_bytes(), &records)
        .map_err(air)?
        .encode();
    assert!(encoded == data, "rebuilt exchange differs");
    // With an explicit switch context the child cannot become a program
    // root. Require its exact rebuilt preimage under the admitted parent.
    if let Some(parent) = context {
        let full = se3::read_program(parent, &[pin]).map_err(air)?;
        let child = se3::inspect(&encoded).map_err(air)?;
        let r = *child.root();
        assert_eq!(
            full.preimage(Tag::Region, r),
            child.preimage(Tag::Region, r)
        );
    }
    let checked = se3::read_regions(context.unwrap_or(&encoded), &[pin], &Approvals::default())
        .map_err(air)?;
    assert_eq!(reader.summaries.into_inner(), Some(checked));
    if program {
        assert_eq!(
            se3::read_program(&encoded, &[pin]).map_err(air)?.encode(),
            data
        );
    }
    assert_eq!(a.pack(&loaded.region, loaded.summary)?, head);
    Ok(())
}

fn main() {
    let mut pool = BTreeMap::new();
    let mut uses = Uses::default();
    let pin = Pin::new(se3::PROFILE, Some(*se3::schema()), Codec::Se3).unwrap();
    let mut checks = 0;
    let mut failures = 0;
    for line in io::stdin().lines() {
        let line = line.unwrap();
        let f = line.split_ascii_whitespace().collect::<Vec<_>>();
        match f.as_slice() {
            ["reset"] => uses = Uses::default(),
            ["direct", name, expected, data] => {
                let b = bytes(data);
                let actual = se3::read_program(&b, &[pin])
                    .map(|g| g.encode())
                    .map_err(air);
                let fresh_pin = Pin::new(se3::PROFILE, Some(*se3::schema()), Codec::Se3).unwrap();
                assert_eq!(
                    actual,
                    se3::read_program(&b, &[fresh_pin])
                        .map(|g| g.encode())
                        .map_err(air)
                );
                let answer = actual.map_or_else(
                    |e| e.to_string(),
                    |v| {
                        assert_eq!(b, v);
                        "accept".to_owned()
                    },
                );
                println!("{name}\t{expected}\t{answer}");
                failures += usize::from(answer != *expected);
                checks += 1;
            }
            ["object", key, name, data] => {
                let ty = ObjectType::ALL
                    .into_iter()
                    .find(|t| t.name() == *name)
                    .unwrap();
                let b = bytes(data);
                assert_eq!(ty.id_of(&b), id(key));
                assert!(pool.insert(key.to_string(), (ty, b)).is_none());
            }
            [
                "check",
                name,
                expected,
                mode,
                key,
                root,
                original,
                context,
                objects @ ..,
            ] => {
                let mut a = Archive::new();
                for k in objects {
                    let (ty, data) = &pool[*k];
                    assert_eq!(a.put(*ty, data.clone()).unwrap(), id(k));
                }
                assert_eq!(a.objects().count(), objects.len());
                assert!(matches!(*mode, "program" | "region"));
                let data = bytes(original);
                let parent = (*context != "-").then(|| bytes(context));
                let run = |state: &mut Uses| {
                    check(
                        a.clone(),
                        id(key),
                        SemDigest::from_bytes(bytes(root).try_into().unwrap()),
                        &data,
                        *mode == "program",
                        parent.as_deref(),
                        state,
                    )
                };
                let actual = run(&mut uses);
                if name.starts_with("retry-") {
                    assert_eq!(actual, run(&mut Uses::default()));
                }
                let answer = actual.map_or_else(
                    |e| e.to_string().replace(": ", "/"),
                    |()| "accept".to_owned(),
                );
                println!("{name}\t{expected}\t{answer}");
                failures += usize::from(answer != *expected);
                checks += 1;
            }
            _ => panic!("expected object or check"),
        }
    }
    assert!(checks > 0);
    assert_eq!(failures, 0, "{checks} storage checks");
}
