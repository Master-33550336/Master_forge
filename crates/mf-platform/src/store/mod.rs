//! Local immutable objects and their transactional catalog.
mod catalog;
mod commit;
mod files;
mod growth;
mod queries;
mod room;
pub use queries::{Discovery, Filter};
mod handles;
mod migration;
pub mod record;
mod segment;
pub(crate) use catalog::project_key;
pub use catalog::{Config, Snapshot, Store};
pub use commit::{AirIdentity, Change, Head, RevisionType};
pub(crate) use commit::{check_license, next_event, register_artifact, register_output};
use files::Files;
pub(crate) use files::{is_upload, upload_uuid};
pub(crate) use growth::{CLOSING_ROW, Growth};
pub use handles::Pin;
use mf_types::ProjectId;
use mf_types::{Area, Bytes, Diagnostic, DomainId, ErrorCode, ObjectId, ObjectType};
use mf_types::{BackingId, RequestId, RevisionId, SemDigest};
pub use room::Purpose;
pub(crate) use room::{Pages, Room, catalog_full};
pub(crate) use segment::Staged;
use std::io;

#[cfg(test)]
mod tests;
#[cfg(all(test, any(target_os = "macos", target_os = "linux")))]
pub(crate) use tests::install::staged_output;

pub type Result<T> = std::result::Result<T, Diagnostic>;

fn error(n: u16, message: impl Into<String>) -> Diagnostic {
    Diagnostic::new(ErrorCode::of(Area::Store, n), message)
}

fn io_error(e: io::Error) -> Diagnostic {
    error(
        1,
        format!("Store I/O failed ({e}). Check the local volume and retry."),
    )
}

/// Internal storage boundary. Callers receive only broker projections.
#[derive(Clone, Copy, Debug)]
pub struct Grant {
    domain: DomainId,
    scope: Option<(ObjectId, u64, u64)>,
}

impl Grant {
    #[cfg(test)]
    pub(crate) fn fixed(domain: DomainId) -> Self {
        Self {
            domain,
            scope: None,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ObjectSpec {
    pub kind: ObjectType,
    pub length: Bytes,
    pub expected: ObjectId,
}

impl ObjectSpec {
    fn check_limit(self, limit: Bytes) -> Result<()> {
        if self.length > limit {
            return Err(error(
                7,
                "Object exceeds its byte limit. Submit a smaller object.",
            ));
        }
        Ok(())
    }

    /// Ingest only names for which the object contract defines an identity.
    pub fn new(name: &str, length: Bytes, expected: ObjectId) -> Result<Self> {
        let kind = ObjectType::ALL
            .into_iter()
            .find(|t| t.name() == name)
            .ok_or_else(|| {
                error(
                    2,
                    "Unsupported object type. Supply blob, manifest or air-segment bytes.",
                )
            })?;
        Ok(Self {
            kind,
            length,
            expected,
        })
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct VerifiedObject {
    domain: DomainId,
    spec: ObjectSpec,
}

impl VerifiedObject {
    pub fn id(self) -> ObjectId {
        self.spec.expected
    }
    pub fn spec(self) -> ObjectSpec {
        self.spec
    }
}

#[inline]
pub(crate) fn cut(_name: &str) {
    #[cfg(test)]
    tests::publication::record(std::path::Path::new(_name));
    #[cfg(test)]
    tests::room::pass(_name);
    #[cfg(test)]
    if std::env::var("MF_TEST_CUT").as_deref() == Ok(_name)
        && std::env::var_os("MF_TEST_ACTION").is_some()
    {
        use std::io::Write;
        println!("\n\x1eMF-CUT:{_name}\x1f");
        io::stdout().flush().unwrap();
        let mut line = String::new();
        io::stdin().read_line(&mut line).unwrap();
        panic!("parent disconnected at {_name}");
    }
}

impl Store {
    pub(crate) fn managed(
        root: &std::path::Path,
        domain: DomainId,
        config: Config,
    ) -> Result<Self> {
        Self::connect(
            root,
            Grant {
                domain,
                scope: None,
            },
            config,
            true,
        )
    }
    pub(crate) fn stage(&mut self, data: &[u8]) -> Result<VerifiedObject> {
        let kind = ObjectType::BLOB;
        let length = Bytes::new(data.len() as u64);
        let spec = ObjectSpec {
            kind,
            length,
            expected: kind.id_of(data),
        };
        let object = self.put_bytes(spec, data, self.config.segment_limit)?;
        self.files.durable(object)?;
        Ok(object)
    }
    /// Stage every part of one request. `rest` counts the rows of the request
    /// which do not register or pin a part. If the catalog may have no room for
    /// all of its rows, no part is staged, and none stays which a killed request
    /// left. The inner answer then says why.
    pub(crate) fn stage_all<'a>(
        &mut self,
        parts: impl Iterator<Item = &'a [u8]> + Clone,
        rest: impl FnOnce(&mut Growth<'_>) -> Result<()>,
    ) -> Result<std::result::Result<Vec<VerifiedObject>, Purpose>> {
        let count = parts.clone().count() as u64;
        if let Some(full) = self.admit(count, rest)? {
            for part in parts {
                self.drop_object(ObjectType::BLOB.id_of(part))?;
            }
            return Ok(Err(full));
        }
        let staged: Result<_> = parts.map(|part| self.stage(part)).collect();
        staged.map(Ok)
    }
    /// The supervisor supplies a bounded stream. An earlier stop may have
    /// published this file without registering it. Verify it before reuse.
    pub(crate) fn stage_output(
        &mut self,
        project: Option<i64>,
        spec: ObjectSpec,
        input: impl io::Read,
        rest: impl FnOnce(&mut Growth<'_>) -> Result<()>,
    ) -> Result<std::result::Result<VerifiedObject, Purpose>> {
        // Only a pinned output of this project needs no new rows for storage.
        // The write transaction still checks the space used by its answer.
        let installed: bool = self
            .db
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM artifact a JOIN pin USING(domain,digest)
                 WHERE a.project=? AND a.domain=? AND a.id=? AND a.digest=a.id)",
                rusqlite::params![project, self.domain(), spec.expected.as_bytes()],
                |r| r.get(0),
            )
            .map_err(catalog::sql)?;
        if !installed && let Some(full) = self.admit(1, rest)? {
            self.drop_object(spec.expected)?;
            return Ok(Err(full));
        }
        if !installed && !self.registered(spec.expected)? {
            let path = self.files.path(spec.expected);
            if !path.try_exists().map_err(io_error)? {
                return self
                    .put_bytes(spec, input, self.config.segment_limit)
                    .map(Ok);
            }
            spec.check_limit(self.config.segment_limit)?;
        }
        let object = VerifiedObject {
            domain: self.files.domain,
            spec,
        };
        self.files.durable(object)?;
        Ok(Ok(object))
    }
    pub(super) fn admit(
        &self,
        objects: u64,
        rest: impl FnOnce(&mut Growth<'_>) -> Result<()>,
    ) -> Result<Option<Purpose>> {
        let now = Pages::of(&self.db).map_err(catalog::sql)?;
        if !self.config.room.is_open(now) {
            return Ok(Some(Purpose::New));
        }
        let mut growth = Growth::new(&self.db)?;
        growth.objects(objects)?;
        rest(&mut growth)?;
        let fits = self.config.room.takes(now, growth.bytes());
        Ok((!fits).then(|| Purpose::NewUpTo(growth.bytes())))
    }
    /// Take back staged bytes which no transaction registered.
    pub(crate) fn unstage(&mut self, objects: &[VerifiedObject]) -> Result<()> {
        objects.iter().try_for_each(|o| self.drop_object(o.id()))
    }
    pub(crate) fn retain(db: &rusqlite::Connection, object: VerifiedObject) -> Result<()> {
        handles::add_pin(db, object).map(drop)
    }
}

impl Store {
    /// Reopen an already registered, pinned blob. The commit preparation verifies its file.
    pub(crate) fn staged_blob(
        &self,
        key: i64,
        id: ObjectId,
        license: &str,
    ) -> Result<VerifiedObject> {
        let domain = self.files.domain;
        let bytes = self
            .db
            .query_row(
                "SELECT o.bytes FROM artifact a JOIN object o USING(domain,digest)
             WHERE a.project=? AND a.domain=? AND a.id=? AND a.digest=a.id
             AND a.license_id=? AND o.kind='blob'
             AND EXISTS(SELECT 1 FROM pin p WHERE p.domain=o.domain AND p.digest=o.digest)",
                rusqlite::params![key, self.domain(), id.as_bytes(), license],
                |r| r.get::<_, i64>(0),
            )
            .map_err(catalog::sql)? as u64;
        Ok(VerifiedObject {
            domain,
            spec: ObjectSpec {
                kind: ObjectType::BLOB,
                length: Bytes::new(bytes),
                expected: id,
            },
        })
    }
    pub(crate) fn blob(&self, id: ObjectId) -> Result<VerifiedObject> {
        let length = self
            .db
            .query_row(
                "SELECT bytes FROM object WHERE domain=? AND digest=? AND kind='blob'",
                rusqlite::params![self.domain(), id.as_bytes()],
                |r| r.get::<_, i64>(0),
            )
            .map_err(catalog::sql)?;
        Ok(VerifiedObject {
            domain: self.files.domain,
            spec: ObjectSpec {
                expected: id,
                length: Bytes::new(length as u64),
                kind: ObjectType::BLOB,
            },
        })
    }
    pub(crate) fn excerpt(
        &self,
        object: VerifiedObject,
        range: std::ops::Range<u64>,
    ) -> Result<Vec<u8>> {
        use std::io::Read;
        let grant = Grant {
            domain: self.files.domain,
            scope: Some((object.id(), range.start, range.end)),
        };
        let mut bytes = Vec::new();
        self.read(object, range, grant)?
            .read_to_end(&mut bytes)
            .map_err(io_error)?;
        Ok(bytes)
    }
}
impl Store {
    pub(crate) fn verify_pins(&self) -> Result<()> {
        let mut stmt=self.db.prepare("SELECT DISTINCT digest,kind,bytes FROM pin JOIN object USING(domain,digest) WHERE domain=?").map_err(catalog::sql)?;
        let mut rows = stmt.query([self.domain()]).map_err(catalog::sql)?;
        while let Some(row) = rows.next().map_err(catalog::sql)? {
            let id = ObjectId::from_bytes(row.get(0).map_err(catalog::sql)?);
            let kind: String = row.get(1).map_err(catalog::sql)?;
            let length = Bytes::new(row.get::<_, i64>(2).map_err(catalog::sql)? as u64);
            self.files.verified(VerifiedObject {
                domain: self.files.domain,
                spec: ObjectSpec::new(&kind, length, id)?,
            })?;
        }
        Ok(())
    }
}
