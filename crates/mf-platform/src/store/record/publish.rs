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
        spec: ObjectSpec,
        bytes: &[u8],
        ceiling: u64,
        new: &mut Vec<ObjectId>,
        buckets: &mut BTreeSet<std::path::PathBuf>,
    ) -> store::Result<VerifiedObject> {
        let path = self.files.path(spec.expected);
        self.files.reserve_part(spec, ceiling)?;
        let bucket = path.parent().unwrap();
        if !bucket.try_exists().map_err(io_error)? {
            buckets.insert(bucket.to_owned());
        }
        // A sync can fail after the rename.
        new.push(spec.expected);
        self.files.put_checked(spec, bytes, spec.length)
    }

    fn discard_record(
        &mut self,
        new: Vec<ObjectId>,
        buckets: BTreeSet<std::path::PathBuf>,
    ) -> store::Result<()> {
        let mut result = Ok(());
        for id in new {
            result = result.and(self.drop_object(id));
        }
        if self.db.is_autocommit() {
            for bucket in buckets {
                // Remove only newly created, empty buckets. A committed
                // object left by an ambiguous outcome keeps its directory.
                match std::fs::remove_dir(bucket) {
                    Ok(()) => {
                        self.files.used = None;
                        result = result.and(store::files::sync_dir(&self.files.objects));
                    }
                    Err(e)
                        if matches!(
                            e.kind(),
                            std::io::ErrorKind::NotFound | std::io::ErrorKind::DirectoryNotEmpty
                        ) => {}
                    Err(e) => result = result.and(Err(io_error(e))),
                }
            }
        }
        result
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
    ) -> store::Result<Vec<RevisionId>> {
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
        Ok(m.parents.iter().map(|p| parents[p].1).collect())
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
        let body_id = ObjectType::MANIFEST.id_of(&bytes);
        let air = Some(AirIdentity {
            ordered_root: m.root,
        });
        let payload = commit::payload(
            p.expected,
            air,
            std::iter::once(body_id).chain(closure.iter().copied()),
            None,
        );
        let replay = commit::replay(
            &self.db,
            key,
            p.request,
            RevisionType::Architecture,
            p.license,
            &payload,
        )?;
        let parents = self.generation(key, m, Some(p.expected))?;
        for &parent in &parents {
            self.load_record(p.project, parent, &mut Uses::default(), codec)?;
        }

        // A retry reads the committed closure. It must never repair a
        // missing object by installing the caller's copy.
        if let Some(head) = replay {
            let stored = self.load_record(
                p.project,
                head.revision.ok_or_else(|| invalid(super::MANIFEST))?,
                &mut Uses::default(),
                codec,
            )?;
            if stored.manifest != *m {
                return Err(invalid(super::MANIFEST));
            }
            return Ok(head);
        }
        commit::check_identity(&self.db, self.domain(), body_id, air)?;
        commit::check_artifacts(
            &self.db,
            key,
            closure.iter().copied().chain([body_id]),
            p.license,
        )?;
        let mut parts = Vec::with_capacity(closure.len() + 1);
        let dependencies = closure.into_iter().map(|id| {
            let (kind, b) = &a.objects[&id];
            (*kind, id, b.as_slice())
        });
        for (kind, id, b) in dependencies.chain([(ObjectType::MANIFEST, body_id, bytes.as_slice())])
        {
            let spec = ObjectSpec {
                kind,
                expected: id,
                length: Bytes::new(b.len() as u64),
            };
            let registered = self.registered(id)?;
            if registered {
                commit::backing(&self.db, self.domain(), spec)?;
            }
            let present = registered || self.files.path(id).try_exists().map_err(io_error)?;
            if present && self.record_bytes(spec)? != b {
                return Err(invalid(Error::Object));
            }
            parts.push((spec, b, present));
        }
        commit::check_head(&self.db, key, p.expected)?;
        let count = parts.len() as u64;
        if let Some(full) = self.admit(count, |growth| {
            // Both rows have nine columns. Allow nine bytes per serial
            // type and header size, and eight per integer. All remaining
            // values are the exact BLOB and text fields in the inserts.
            let header = 10 * 9;
            let media = parts
                .iter()
                .map(|(spec, _, _)| spec.kind.name().len())
                .max()
                .unwrap() as u64;
            let artifact = header + 2 * 8 + 2 * 32 + media + 5 + p.license.len() as u64;
            let event = header + 3 * 8 + 16 + 32 + 5 + 5 + 8 + payload.len() as u64;
            growth.long_rows("artifact", count, artifact)?;
            growth.long_rows("event", 1, event)?;
            growth.rows("revision_object", count - 1)?;
            growth.rows("edge", parents.len() as u64)?;
            for table in ["air_identity", "revision", "head", "outbox", "receipt"] {
                growth.rows(table, 1)?;
            }
            Ok(())
        })? {
            return Err(catalog_full(full));
        }
        let uploads = parts
            .iter()
            .filter_map(|&(spec, _, present)| (!present).then_some(spec));
        let ceiling = self.files.reserve_uploads(uploads, self.quota()?)?;
        let mut new = Vec::new();
        let mut buckets = BTreeSet::new();
        let result = (|| {
            let mut objects = Vec::with_capacity(parts.len());
            for (spec, b, present) in parts {
                // The writer lock spans preflight, staging and publication.
                let object = if present {
                    VerifiedObject {
                        domain: self.files.domain,
                        spec,
                    }
                } else {
                    self.stage_record(spec, b, ceiling, &mut new, &mut buckets)?
                };
                objects.push(object);
            }
            let body = objects.pop().unwrap();
            self.commit_validated(
                p.project,
                Some(p.expected),
                Change {
                    request: p.request,
                    revision_type: RevisionType::Architecture,
                    license_id: p.license,
                    body,
                    dependencies: &objects,
                    air,
                    discovery: None,
                },
                "air-se/3",
                &parents,
            )
        })();
        if result.is_err() {
            self.discard_record(new, buckets)?;
        }
        result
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
        let parents = self.generation(key, &manifest, None)?;
        let mut edges = self
            .db
            .prepare("SELECT parent, relation FROM edge WHERE project=? AND child=?")
            .map_err(sql)?;
        let mut rows = edges.query(params![key, rev]).map_err(sql)?;
        let mut expected: BTreeSet<_> = parents.iter().map(|p| p.raw() as i64).collect();
        while let Some(row) = rows.next().map_err(sql)? {
            if row.get::<_, String>(1).map_err(sql)? != "parent"
                || !expected.remove(&row.get::<_, i64>(0).map_err(sql)?)
            {
                return Err(invalid(super::MANIFEST));
            }
        }
        if !expected.is_empty() {
            return Err(invalid(super::MANIFEST));
        }
        let first = parents.first().copied();
        if *manifest.root.as_bytes() != root {
            return Err(invalid(Error::Root));
        }
        Ok((Revision { manifest, regions }, first))
    }
}
