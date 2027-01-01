use super::{Archive, Error, Language, Loaded, Manifest, Uses, profile};
use crate::store::{
    self, AirIdentity, Change, Head, ObjectSpec, RevisionType, Store, VerifiedObject, catalog::sql,
    catalog_full, commit, error, io_error,
};
use mf_types::{Bytes, Diagnostic, ObjectId, ObjectType, ProjectId, RequestId, RevisionId};
use rusqlite::params;
use std::{
    collections::{BTreeMap, BTreeSet},
    io::Read,
};

pub struct Revision {
    pub manifest: Manifest,
    pub regions: BTreeMap<ObjectId, Loaded>,
}
pub struct Publication<'a> {
    pub project: ProjectId,
    pub expected: Head,
    pub request: RequestId,
    pub license: &'a str,
    pub manifest: &'a Manifest,
}

fn invalid(e: Error) -> Diagnostic {
    error(
        25,
        format!(
            "Stored AIR record refused ({e}). Restore the verified record and all its objects."
        ),
    )
}
impl Archive {
    fn revision(
        &self,
        m: &Manifest,
        codec: &impl Language,
        uses: &mut Uses,
    ) -> super::Result<(BTreeMap<ObjectId, Loaded>, BTreeSet<ObjectId>)> {
        self.expect_blob(profile())?;
        let (regions, mut closure) = self.checked(m.record, uses, codec)?;
        m.check_root(regions[&m.record].root)?;
        for id in std::iter::once(m.lock)
            .chain(m.source)
            .chain(m.attachments.iter().map(|p| p.1))
        {
            self.expect_blob(id)?;
            closure.insert(id);
        }
        Ok((regions, closure))
    }
    fn expect_blob(&self, id: ObjectId) -> super::Result<()> {
        let (kind, b) = self.objects.get(&id).ok_or(Error::Missing)?;
        if kind.id_of(b) != id {
            return Err(Error::Object);
        }
        if *kind != ObjectType::BLOB {
            return Err(Error::Kind);
        }
        Ok(())
    }
}
impl Store {
    fn stage_record(
        &mut self,
        kind: ObjectType,
        id: ObjectId,
        b: &[u8],
    ) -> store::Result<VerifiedObject> {
        let length = Bytes::new(b.len() as u64);
        let spec = ObjectSpec {
            kind,
            length,
            expected: id,
        };
        let object = VerifiedObject {
            domain: self.files.domain,
            spec,
        };
        if self.files.path(id).try_exists().map_err(io_error)? {
            if self.record_bytes(spec)? != b {
                return Err(invalid(Error::Object));
            }
            return Ok(object);
        }
        self.files.reserve(spec, self.quota()?)?;
        self.files.put_checked(spec, b, length)
    }
    fn record_bytes(&self, spec: ObjectSpec) -> store::Result<Vec<u8>> {
        if spec.length.get() > super::MAX_OBJECT as u64 {
            return Err(invalid(Error::Limit));
        }
        let object = VerifiedObject {
            domain: self.files.domain,
            spec,
        };
        let mut b = Vec::new();
        self.files
            .verified(object)?
            .read_to_end(&mut b)
            .map_err(io_error)?;
        Ok(b)
    }

    fn parent_manifest(&self, key: i64, parent: ObjectId) -> store::Result<(Manifest, RevisionId)> {
        let (size,revision)=self.db.query_row(
            "SELECT o.bytes,v.id FROM revision v JOIN artifact a ON v.project=a.project AND v.body=a.id
             JOIN object o ON a.domain=o.domain AND a.digest=o.digest
             WHERE v.project=? AND v.body=? AND o.kind='manifest' AND v.type='architecture' ORDER BY v.id DESC LIMIT 1",
            params![key,parent.as_bytes()],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,i64>(1)?))).map_err(sql)?;
        let b = self.record_bytes(ObjectSpec {
            kind: ObjectType::MANIFEST,
            length: Bytes::new(size as u64),
            expected: parent,
        })?;
        Ok((
            Manifest::parse(&b).map_err(invalid)?,
            RevisionId::from_raw(revision as u64),
        ))
    }
    fn generation(
        &self,
        key: i64,
        m: &Manifest,
        expected: Option<Head>,
    ) -> store::Result<Option<RevisionId>> {
        let mut parents = BTreeMap::new();
        for &p in &m.parents {
            let (manifest, r) = self.parent_manifest(key, p)?;
            parents.insert(p, (manifest.generation, r));
        }
        let first = m.parents.first().map(|p| parents[p].1);
        if expected.is_some_and(|prior| first != prior.revision) {
            return Err(invalid(super::MANIFEST));
        }
        m.check_generation(|id| Ok(parents[&id].0))
            .map_err(invalid)?;
        Ok(first)
    }

    /// JOIN: the production writer stays off until the pinned language
    /// checker and the profile switch are installed together.
    pub fn publish_record(
        &mut self,
        p: Publication<'_>,
        a: &Archive,
        codec: &impl Language,
    ) -> store::Result<Head> {
        if !cfg!(test) {
            return Err(error(
                25,
                "Packed AIR writes are off. Keep the original segment.",
            ));
        }
        let key = commit::project(&self.db, self.domain(), p.project)?;
        let m = p.manifest;
        let bytes = m.encode().map_err(invalid)?;
        let (_, closure) = a
            .revision(m, codec, &mut Uses::default())
            .map_err(invalid)?;
        self.generation(key, m, Some(p.expected))?;
        if let Some(full) = self.admit(closure.len() as u64 + 1, |_| Ok(()))? {
            return Err(catalog_full(full));
        }
        let mut dependencies = Vec::new();
        for id in closure {
            let (kind, b) = &a.objects[&id];
            dependencies.push(self.stage_record(*kind, id, b)?);
        }
        let body = self.stage_record(
            ObjectType::MANIFEST,
            ObjectType::MANIFEST.id_of(&bytes),
            &bytes,
        )?;
        self.commit_validated(
            p.project,
            Some(p.expected),
            Change {
                request: p.request,
                revision_type: RevisionType::Architecture,
                license_id: p.license,
                body,
                dependencies: &dependencies,
                air: Some(AirIdentity {
                    ordered_root: m.root,
                }),
                discovery: None,
            },
            "air-se/3",
        )
    }

    /// Select the exact revision. A semantic root is never an object locator.
    pub fn load_record(
        &self,
        project: ProjectId,
        revision: RevisionId,
        uses: &mut Uses,
        codec: &impl Language,
    ) -> store::Result<Revision> {
        self.checked_revision(project, revision, uses, codec)
            .map(|(value, _)| value)
    }

    /// JOIN: the side-table reader checks the old address and kind in this parent.
    /// Read the revision that was edited, even when the child is a merge.
    /// A parentless manifest is the only successful lookup with no result.
    /// A broken parent or an unavailable attachment fails the read.
    pub fn load_first_parent(
        &self,
        project: ProjectId,
        revision: RevisionId,
        uses: &mut Uses,
        codec: &impl Language,
    ) -> store::Result<Option<Revision>> {
        let (_, first) = self.checked_revision(project, revision, uses, codec)?;
        first
            .map(|id| self.load_record(project, id, uses, codec))
            .transpose()
    }

    fn checked_revision(
        &self,
        project: ProjectId,
        revision: RevisionId,
        uses: &mut Uses,
        codec: &impl Language,
    ) -> store::Result<(Revision, Option<RevisionId>)> {
        let key = commit::project(&self.db, self.domain(), project)?;
        let rev = revision.raw() as i64;
        let (body,root)=self.db.query_row(
            "SELECT v.body,s.semantic_root FROM revision v JOIN air_identity s ON v.body=s.digest
             WHERE v.project=? AND v.id=? AND v.type='architecture' AND s.domain=? AND s.profile='ordered' AND s.schema_version='air-se/3'",
            params![key,rev,self.domain()],|r|Ok((r.get::<_,[u8;32]>(0)?,r.get::<_,[u8;32]>(1)?))).map_err(sql)?;
        let (manifest, _) = self.parent_manifest(key, ObjectId::from_bytes(body))?;
        let mut a = Archive {
            objects: BTreeMap::new(),
        };
        let mut stmt = self
            .db
            .prepare(
                "SELECT o.digest,o.kind,o.bytes FROM revision_object d
            JOIN artifact a ON d.project=a.project AND d.artifact=a.id
            JOIN object o ON a.domain=o.domain AND a.digest=o.digest
            WHERE d.project=? AND d.revision=? AND o.domain=? ORDER BY d.ordinal",
            )
            .map_err(sql)?;
        let mut rows = stmt.query(params![key, rev, self.domain()]).map_err(sql)?;
        while let Some(row) = rows.next().map_err(sql)? {
            let id = ObjectId::from_bytes(row.get(0).map_err(sql)?);
            let kind: String = row.get(1).map_err(sql)?;
            let spec = ObjectSpec::new(
                &kind,
                Bytes::new(row.get::<_, i64>(2).map_err(sql)? as u64),
                id,
            )?;
            let b = self.record_bytes(spec)?;
            a.objects.insert(id, (spec.kind, b));
        }
        let (regions, _) = a.revision(&manifest, codec, uses).map_err(invalid)?;
        let first = self.generation(key, &manifest, None)?;
        if *manifest.root.as_bytes() != root {
            return Err(invalid(Error::Root));
        }
        Ok((Revision { manifest, regions }, first))
    }
}
