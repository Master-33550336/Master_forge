use mf_air::side::*;
use mf_types::{ObjectId, ProjectId, SemDigest};
use std::cell::Cell;
fn obj(i: u8) -> ObjectId {
    ObjectId::from_bytes([i; 32])
}
fn rev(i: u8) -> Revision {
    Revision {
        project: ProjectId::from_raw(1),
        manifest: obj(i),
        record: obj(2),
        profile: obj(3),
        schema: [4; 32],
        root: SemDigest::from_bytes([5; 32]),
    }
}
#[derive(Debug, PartialEq)]
struct Name(String);
impl Attachment for Name {
    const KIND: Kind = Kind::Names;
    const SCHEMA: [u8; 32] = [6; 32];
}
struct Access(Cell<bool>);
impl Authority for Access {
    fn verified(&self, r: &Revision, a: &[Entry]) -> bool {
        r.project == ProjectId::from_raw(1) && a.iter().all(|e| e.object == obj(7))
    }
    fn load_first_parent(
        &self,
        r: &Revision,
    ) -> Result<Option<(Revision, Vec<Entry>)>, mf_air::Error> {
        if r == &rev(9) {
            return Err(mf_air::Error::Invalid("missing first parent"));
        }
        if r == &rev(3) {
            return Ok(Some((rev(2), vec![])));
        }
        if r != &rev(2) && r != &rev(8) {
            return Ok(None);
        }
        let object = if r == &rev(8) { obj(9) } else { obj(7) };
        Ok(Some((
            rev(1),
            vec![Entry::new(
                Address::Region(rev(1).root),
                object,
                Name("old".into()),
            )],
        )))
    }
    fn allows(&self, _: &Revision, _: &Address, _: Kind) -> bool {
        self.0.get()
    }
    fn applies(&self, _: &Revision, e: &Entry) -> bool {
        e.schema == Name::SCHEMA
    }
    fn maps(&self, _: &Revision, old: &Address, _: &Revision, new: &Address) -> bool {
        old == new
    }
}
#[test]
fn all_five_answers_and_live_authority() {
    let access = Access(Cell::new(true));
    let a = Address::Region(rev(1).root);
    let entry = Entry::new(a.clone(), obj(7), Name("old".into()));
    let old = Snapshot::open(&access, rev(1), vec![entry]).unwrap();
    assert!(matches!(old.side::<Name>(&rev(1),&a,Kind::Names),Answer::Value(Name(s)) if s=="old"));
    assert!(matches!(
        old.side::<Name>(&rev(1), &a, Kind::Other(99)),
        Answer::Unsupported
    ));
    assert!(matches!(
        old.side::<Name>(&rev(2), &a, Kind::Names),
        Answer::Refused(_)
    ));
    let new = old
        .edit(rev(2), vec![Edit::Detach("removed".into())], vec![])
        .unwrap();
    assert_eq!(old.revision().root, new.revision().root);
    assert!(matches!(
        new.side::<Name>(&rev(2), &a, Kind::Names),
        Answer::Detached("removed")
    ));
    assert!(matches!(
        old.side::<Name>(&rev(1), &a, Kind::Names),
        Answer::Value(_)
    ));
    let empty = Snapshot::open(&access, rev(3), vec![]).unwrap();
    assert!(matches!(
        empty.side::<Name>(&rev(3), &a, Kind::Names),
        Answer::Absent
    ));
    access.0.set(false);
    assert!(matches!(
        old.side::<Name>(&rev(1), &a, Kind::Names),
        Answer::Refused(_)
    ));
    assert!(matches!(
        empty.side::<Name>(&rev(3), &a, Kind::Names),
        Answer::Refused(_)
    ));
}
#[test]
fn ambiguous_rows_never_select_the_first_match() {
    let access = Access(Cell::new(true));
    let root = rev(1).root;
    let node = SemDigest::from_bytes([8; 32]);
    let row = |row| Address::Occurrence {
        region: root,
        node,
        path: vec![],
        row,
        port: 0,
    };
    let entry = |n| Entry::new(row(n), obj(7), Name(n.to_string()));
    let snap = Snapshot::open(&access, rev(1), vec![entry(0), entry(1)]).unwrap();
    assert!(
        matches!(snap.side::<Name>(&rev(1),&Address::Node{region:root,node},Kind::Names),Answer::Refused(xs) if xs==[row(0),row(1)])
    );
    assert!(
        matches!(snap.side::<Name>(&rev(1),&row(1),Kind::Names),Answer::Value(Name(s)) if s=="1")
    );
    assert!(snap.edit(rev(2), vec![], vec![]).is_err());
    assert!(
        snap.edit(rev(2), vec![Edit::Keep(row(1)), Edit::Keep(row(1))], vec![])
            .is_err()
    );
    let mut other = rev(1);
    other.project = ProjectId::from_raw(2);
    assert!(Snapshot::open(&access, other, vec![]).is_err());
    assert!(
        Snapshot::open(
            &access,
            rev(1),
            vec![Entry::new(row(1), obj(9), Name("wrong".into()))]
        )
        .is_err()
    );
}

#[test]
fn edits_require_complete_mappings_and_current_rights() {
    let access = Access(Cell::new(true));
    let a = Address::Region(rev(1).root);
    let b = Address::Region(SemDigest::from_bytes([9; 32]));
    let entry = |s: &str| Entry::new(a.clone(), obj(7), Name(s.into()));
    let old = Snapshot::open(&access, rev(1), vec![entry("before")]).unwrap();
    let keep = || vec![Edit::Keep(a.clone())];
    let replace = || vec![Edit::Replace(a.clone())];
    assert!(old.edit(rev(1), keep(), vec![]).is_err());
    assert!(old.edit(rev(2), vec![Edit::Keep(b)], vec![]).is_err());
    assert!(
        old.edit(rev(2), vec![Edit::Detach(String::new())], vec![])
            .is_err()
    );
    assert!(old.edit(rev(2), keep(), vec![entry("duplicate")]).is_err());
    assert!(old.edit(rev(2), replace(), vec![]).is_err());
    let new = old.edit(rev(2), replace(), vec![entry("after")]).unwrap();
    assert_eq!(new.revision().root, old.revision().root);
    assert!(
        matches!(new.side::<Name>(&rev(2),&a,Kind::Names),Answer::Value(Name(s)) if s=="after")
    );
    assert!(
        matches!(old.side::<Name>(&rev(1),&a,Kind::Names),Answer::Value(Name(s)) if s=="before")
    );
    access.0.set(false);
    assert!(old.edit(rev(2), keep(), vec![]).is_err());
    // There is no new attachment to check. The old table still needs access.
    assert!(
        old.edit(rev(2), vec![Edit::Detach("removed".into())], vec![])
            .is_err()
    );
}

#[test]
fn evidence_cannot_be_copied_as_an_approval() {
    struct Proof;
    impl Attachment for Proof {
        const KIND: Kind = Kind::Evidence;
        const SCHEMA: [u8; 32] = Name::SCHEMA;
    }
    let access = Access(Cell::new(true));
    let a = Address::Region(rev(1).root);
    let old = Snapshot::open(&access, rev(1), vec![Entry::new(a.clone(), obj(7), Proof)]).unwrap();
    assert!(matches!(
        old.side::<Proof>(&rev(1), &a, Kind::Evidence),
        Answer::Value(_)
    ));
    assert!(old.edit(rev(2), vec![Edit::Keep(a)], vec![]).is_err());
}

#[test]
fn a_reopened_revision_has_the_same_deletion_answer() {
    let access = Access(Cell::new(true));
    let a = Address::Region(rev(1).root);
    let parent = Snapshot::open(
        &access,
        rev(1),
        vec![Entry::new(a.clone(), obj(7), Name("old".into()))],
    )
    .unwrap();
    let child = parent
        .edit(rev(2), vec![Edit::Detach("removed".into())], vec![])
        .unwrap();
    let reopened = Snapshot::open(&access, rev(2), vec![]).unwrap();
    for snap in [&child, &reopened] {
        assert_eq!(
            snap.side::<Name>(&rev(2), &a, Kind::Names),
            Answer::Detached("removed")
        );
        assert_eq!(
            snap.side::<Name>(
                &rev(2),
                &Address::Region(SemDigest::from_bytes([9; 32])),
                Kind::Names
            ),
            Answer::Absent
        );
    }
    assert!(
        parent
            .edit(rev(2), vec![Edit::Detach("different".into())], vec![])
            .is_err()
    );
}

#[test]
fn only_a_verified_first_parent_can_supply_deletions() {
    let access = Access(Cell::new(true));
    for missing_or_unverified in [rev(9), rev(8)] {
        assert!(Snapshot::open(&access, missing_or_unverified, vec![]).is_err());
    }
    let a = Address::Region(rev(1).root);
    let child = Snapshot::open(&access, rev(2), vec![]).unwrap();
    let grandchild = child.edit(rev(3), vec![], vec![]).unwrap();
    assert_eq!(
        grandchild.side::<Name>(&rev(3), &a, Kind::Names),
        Answer::Absent
    );
    assert!(child.edit(rev(4), vec![], vec![]).is_err());
    access.0.set(false);
    assert!(matches!(
        child.side::<Name>(&rev(2), &a, Kind::Names),
        Answer::Refused(_)
    ));
}
