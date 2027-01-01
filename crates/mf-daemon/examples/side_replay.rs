//! Cross-crate storage test. The argument is the freshly built platform
//! unit-test binary. Only that binary can publish the disposable fixture.
use mf_air::{
    Error, se3,
    side::{Address, Answer, Attachment, Authority, Entry, Kind, Revision, Snapshot},
};
use mf_platform::store::record::{Manifest, profile};
use mf_types::{ObjectType, ProjectId};
use std::{collections::BTreeMap, fs, io, path::PathBuf, process::Command};

#[derive(Debug, PartialEq)]
struct Name;
impl Attachment for Name {
    const KIND: Kind = Kind::Names;
    const SCHEMA: [u8; 32] = [1; 32];
}
struct Checked {
    record: String,
    root: se3::Digest,
    summaries: BTreeMap<se3::Digest, se3::RegionSummary>,
}

// Independently encoded chain exchanges, in first-parent then child order.
fn read_chain(line: String, fanout: usize) -> Checked {
    let [name, record, hex] = &*line.split_ascii_whitespace().collect::<Vec<_>>() else {
        panic!("supply the two stored chain controls");
    };
    assert_eq!(*name, format!("chain-300-{fanout}"));
    assert!(hex.len().is_multiple_of(2));
    let data = (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
        .collect::<Vec<_>>();
    let pin = se3::Pin::new(se3::PROFILE, Some(*se3::schema()), se3::Codec::Se3).unwrap();
    let program = se3::read_program(&data, &[pin]).unwrap();
    let summaries = se3::read_regions(&data, &[pin], &se3::Approvals::default()).unwrap();
    Checked {
        record: record.to_string(),
        root: *program.root(),
        summaries,
    }
}

struct Fixture {
    first: Checked,
    child: Checked,
    binary: PathBuf,
    dir: PathBuf,
}
impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.dir).unwrap();
    }
}
impl Fixture {
    fn invoke(&self, action: &str) {
        let result = Command::new(&self.binary)
            .current_dir(&self.dir)
            .args(["--exact", "store::tests::crash::side_table_fixture"])
            .env("MF_SIDE_FIXTURE", action)
            .output()
            .unwrap();
        assert!(
            result.status.success() && String::from_utf8_lossy(&result.stdout).contains("1 passed"),
            "{result:?}"
        );
    }
    fn load(&self, action: &str) -> Manifest {
        self.invoke(action);
        let path = self.dir.join("checked");
        let bytes = fs::read(&path).unwrap();
        fs::remove_file(path).unwrap();
        let m = Manifest::parse(&bytes).unwrap();
        assert_eq!(bytes, m.encode().unwrap());
        let expected = match action {
            "first" => &self.first,
            "child" => &self.child,
            _ => unreachable!(),
        };
        assert_eq!(m.record.to_hex(), expected.record);
        assert_eq!(m.root.as_bytes(), &expected.root);
        let path = self.dir.join("summaries");
        let data = fs::read(&path).unwrap();
        fs::remove_file(path).unwrap();
        let mut regions = expected.summaries.clone();
        assert!(data.len().is_multiple_of(34));
        for entry in data.chunks_exact(34) {
            let key: se3::Digest = entry[..32].try_into().unwrap();
            let flags = regions.remove(&key).unwrap();
            assert_eq!(
                entry[32..],
                [flags.can_stop as u8, flags.nondeterministic as u8]
            );
        }
        assert!(regions.is_empty());
        m
    }
}
fn revision(m: &Manifest) -> Revision {
    Revision {
        project: ProjectId::from_raw(10),
        manifest: ObjectType::MANIFEST.id_of(&m.encode().unwrap()),
        record: m.record,
        profile: profile(),
        schema: *se3::schema(),
        root: m.root,
    }
}
struct Access<'a> {
    fixture: &'a Fixture,
    child: Manifest,
    parent: Manifest,
}
impl Authority for Access<'_> {
    fn verified(&self, r: &Revision, entries: &[Entry]) -> bool {
        if r == &revision(&self.child) {
            return entries.is_empty() && self.child.attachments.iter().all(|(k, _)| *k != 0);
        }
        r == &revision(&self.parent)
            && matches!(entries,[entry] if entry.address==Address::Region(r.root)
            && entry.value::<Name>()==Some(&Name) && self.parent.attachments.contains(&(0,entry.object)))
    }
    fn load_first_parent(&self, r: &Revision) -> Result<Option<(Revision, Vec<Entry>)>, Error> {
        let first = self.fixture.load("first");
        let parent = revision(&first);
        if revision(&self.child) != *r
            || first != self.parent
            || self.child.parents.first() != Some(&parent.manifest)
        {
            return Err(Error::Invalid("verify the first parent"));
        }
        let id = ObjectType::BLOB.id_of(b"parent names");
        assert!(first.attachments.contains(&(0, id)));
        let entry = Entry::new(Address::Region(parent.root), id, Name);
        Ok(Some((parent, vec![entry])))
    }
    fn allows(&self, r: &Revision, address: &Address, kind: Kind) -> bool {
        (r == &revision(&self.child) || r == &revision(&self.parent))
            && kind == Kind::Names
            && matches!(address, Address::Region(_))
    }
    fn applies(&self, r: &Revision, e: &Entry) -> bool {
        self.verified(r, std::slice::from_ref(e))
    }
    fn maps(&self, _: &Revision, old: &Address, _: &Revision, new: &Address) -> bool {
        old == new
    }
}

fn main() {
    let binary = fs::canonicalize(
        std::env::args_os()
            .nth(1)
            .expect("supply the platform test binary"),
    )
    .unwrap();
    let mut lines = io::stdin().lines();
    let first = read_chain(lines.next().unwrap().unwrap(), 7);
    let child = read_chain(lines.next().unwrap().unwrap(), 8);
    assert!(lines.next().is_none());
    let dir = std::env::temp_dir().join(format!("mf-side-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let fixture = Fixture {
        binary,
        dir,
        first,
        child,
    };
    fixture.invoke("write");
    let parent = fixture.load("first");
    let child = fixture.load("child");
    assert_eq!(child.parents.len(), 2);
    assert_eq!(child.generation, 2);
    assert_eq!(parent.generation, 1);
    let old = revision(&parent);
    let current = revision(&child);
    assert_ne!(current.root, old.root);
    let access = Access {
        fixture: &fixture,
        child,
        parent,
    };
    let reopened = Snapshot::open(&access, current.clone(), vec![]).unwrap();
    assert_eq!(
        reopened.side::<Name>(&current, &Address::Region(old.root), Kind::Names),
        Answer::Detached("removed")
    );
    assert_eq!(
        reopened.side::<Name>(&current, &Address::Region(current.root), Kind::Names),
        Answer::Absent
    );
    assert!(matches!(
        reopened.side::<Name>(&old, &Address::Region(old.root), Kind::Names),
        Answer::Refused(_)
    ));
    let mut wrong = access;
    wrong.parent = wrong.child.clone();
    assert!(Snapshot::open(&wrong, current, vec![]).is_err());
}
