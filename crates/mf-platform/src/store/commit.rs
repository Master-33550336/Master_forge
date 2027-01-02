use super::*;
use catalog::{project_key, sql};
use rusqlite::{Connection, OptionalExtension, Params, Transaction, params};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Head {
    pub revision: Option<RevisionId>,
    pub generation: u64,
}

impl Head {
    /// An explicit expectation for the first write.
    pub const EMPTY: Self = Self {
        revision: None,
        generation: 0,
    };

    fn at(n: u64) -> Self {
        Self {
            revision: Some(RevisionId::from_raw(n)),
            generation: n,
        }
    }
}

/// Validated by the AIR caller. Object identity and semantic identity are distinct.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AirIdentity {
    pub ordered_root: SemDigest,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RevisionType {
    Architecture,
    Mechanism,
    Dataset,
    Config,
    Proof,
    Model,
    Knowledge,
    Finding,
    Evaluation,
    Extension,
    Report,
    MetricPartition,
    Environment,
}

impl RevisionType {
    pub(crate) fn named(name: &str) -> Option<Self> {
        use RevisionType::*;
        [
            Architecture,
            Mechanism,
            Dataset,
            Config,
            Proof,
            Model,
            Knowledge,
            Finding,
            Evaluation,
            Extension,
            Report,
            MetricPartition,
            Environment,
        ]
        .into_iter()
        .find(|kind| kind.name() == name)
    }
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Architecture => "architecture",
            Self::Mechanism => "mechanism",
            Self::Dataset => "dataset",
            Self::Config => "config",
            Self::Proof => "proof",
            Self::Model => "model",
            Self::Knowledge => "knowledge",
            Self::Finding => "finding",
            Self::Evaluation => "evaluation",
            Self::Extension => "extension",
            Self::Report => "report",
            Self::MetricPartition => "metric_partition",
            Self::Environment => "environment",
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Change<'a> {
    pub request: RequestId,
    pub revision_type: RevisionType,
    /// Applies to all artifacts in this change.
    pub license_id: &'a str,
    pub body: VerifiedObject,
    pub dependencies: &'a [VerifiedObject],
    pub air: Option<AirIdentity>,
    pub discovery: Option<Discovery>,
}

pub(super) fn project(db: &Connection, domain: i64, id: ProjectId) -> Result<i64> {
    project_key(db, domain, id)?
        .ok_or_else(|| error(20, "Project unavailable. Open a project in this domain."))
}

fn head(db: &Connection, key: i64) -> Result<Head> {
    db.query_row(
        "SELECT revision,generation FROM head WHERE project=? AND name='main'",
        [key],
        |r| {
            Ok(Head {
                revision: Some(RevisionId::from_raw(r.get::<_, i64>(0)? as u64)),
                generation: r.get::<_, i64>(1)? as u64,
            })
        },
    )
    .optional()
    .map_err(sql)
    .map(|h| h.unwrap_or(Head::EMPTY))
}

impl Snapshot {
    pub fn head(&self, id: ProjectId) -> Result<Head> {
        self.query(|db, domain| head(db, project(db, domain, id)?))
    }
}

pub(super) fn write(
    db: &Connection,
    name: &str,
    statement: &str,
    args: impl Params,
) -> Result<usize> {
    cut(&format!("before {name}"));
    let n = db.execute(statement, args).map_err(sql)?;
    cut(&format!("after {name}"));
    Ok(n)
}

/// One statement that begins new work, in its own transaction.
pub(super) fn write_new(
    db: &Connection,
    room: Room,
    name: &str,
    statement: &str,
    args: impl Params,
) -> Result<()> {
    let tx = db.unchecked_transaction().map_err(sql)?;
    let before = room.begin(&tx)?;
    cut(&format!("before {name}"));
    tx.execute(statement, args).map_err(sql)?;
    room.end(&tx, before)?;
    tx.commit().map_err(sql)?;
    cut(&format!("after {name}"));
    Ok(())
}

pub(super) fn register(
    db: &Connection,
    object: VerifiedObject,
    air: Option<AirIdentity>,
) -> Result<BackingId> {
    let spec = object.spec;
    let length = catalog_length(spec)?;
    let domain = object.domain.raw() as i64;
    write(
        db,
        "object",
        "INSERT INTO object(domain,digest,kind,bytes,born) VALUES(?,?,?,?,unixepoch())
        ON CONFLICT(domain,digest) DO NOTHING",
        params![domain, spec.expected.as_bytes(), spec.kind.name(), length],
    )?;
    write(
        db,
        "identity_decision",
        "INSERT INTO identity_decision VALUES(?,?,?) ON CONFLICT(domain,digest) DO NOTHING",
        params![
            domain,
            spec.expected.as_bytes(),
            air.map(|a| *a.ordered_root.as_bytes())
        ],
    )?;
    backing(db, domain, spec)
}

fn catalog_length(spec: ObjectSpec) -> Result<i64> {
    i64::try_from(spec.length.get()).map_err(|_| {
        error(
            26,
            "Object too large for this catalog. Use a smaller object.",
        )
    })
}

pub(super) fn backing(db: &Connection, domain: i64, spec: ObjectSpec) -> Result<BackingId> {
    let length = catalog_length(spec)?;
    db.query_row(
        "SELECT backing FROM object WHERE domain=? AND digest=? AND kind=? AND bytes=?",
        params![domain, spec.expected.as_bytes(), spec.kind.name(), length],
        |r| r.get::<_, i64>(0).map(|id| BackingId::from_raw(id as u64)),
    )
    .map_err(sql)
}

pub(super) fn finish(tx: Transaction<'_>) -> Result<()> {
    cut("before commit");
    tx.commit().map_err(sql)?;
    cut("after commit");
    Ok(())
}

pub(super) fn payload(
    prior: Head,
    air: Option<AirIdentity>,
    objects: impl Iterator<Item = ObjectId>,
    discovery: Option<Discovery>,
) -> Vec<u8> {
    let mut payload = Vec::new();
    payload.extend(prior.generation.to_le_bytes());
    payload.push(prior.revision.is_some() as u8);
    payload.extend(prior.revision.map_or(0, RevisionId::raw).to_le_bytes());
    payload.push(air.is_some() as u8);
    if let Some(air) = air {
        payload.extend(air.ordered_root.as_bytes());
    }
    for id in objects {
        payload.extend(id.as_bytes());
    }
    if let Some(keys) = discovery {
        // The extra discriminator distinguishes this suffix from three more object IDs.
        payload.push(1);
        payload.extend(keys.execution);
        payload.extend(keys.subject);
        payload.extend(keys.workload);
    }
    payload
}

pub(super) fn replay(
    db: &Connection,
    key: i64,
    request: RequestId,
    revision_type: RevisionType,
    license_id: &str,
    payload: &[u8],
) -> Result<Option<Head>> {
    let replay = db
        .query_row(
            "SELECT r.revision,e.payload,v.type,a.license_id
            FROM receipt r JOIN event e USING(project,seq)
            JOIN revision v ON v.project=r.project AND v.id=r.revision
            JOIN artifact a ON a.project=v.project AND a.id=v.body
            WHERE r.project=? AND r.request=?",
            params![key, request.raw().to_le_bytes()],
            |r| {
                Ok((
                    r.get::<_, i64>(0)? as u64,
                    r.get::<_, Vec<u8>>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                ))
            },
        )
        .optional()
        .map_err(sql)?;
    if let Some((n, bytes, kind, license)) = replay {
        return if bytes == payload && kind == revision_type.name() && license == license_id {
            Ok(Some(Head::at(n)))
        } else {
            Err(error(
                22,
                "Request already used for a different change. Use a fresh request ID.",
            ))
        };
    }
    Ok(None)
}

pub(crate) fn check_license(license: &str) -> Result<()> {
    if license.trim().is_empty() {
        return Err(error(27, "Artifact license missing. Supply a license ID."));
    }
    Ok(())
}

fn license_conflict() -> Diagnostic {
    error(
        28,
        "Artifact license differs. Check the original license ID.",
    )
}

pub(super) fn check_artifacts(
    db: &Connection,
    key: i64,
    ids: impl Iterator<Item = ObjectId>,
    license: &str,
) -> Result<()> {
    check_license(license)?;
    let mut query = db
        .prepare("SELECT license_id FROM artifact WHERE project=? AND id=?")
        .map_err(sql)?;
    for id in ids {
        let mut rows = query.query(params![key, id.as_bytes()]).map_err(sql)?;
        if let Some(row) = rows.next().map_err(sql)?
            && row.get_ref(0).map_err(sql)? != rusqlite::types::ValueRef::Text(license.as_bytes())
        {
            return Err(license_conflict());
        }
    }
    Ok(())
}

pub(super) fn check_identity(
    db: &Connection,
    domain: i64,
    body: ObjectId,
    air: Option<AirIdentity>,
) -> Result<bool> {
    // The first registration fixes both presence and value, including
    // registrations made by pins and dependencies in other projects.
    let registered = db
        .query_row(
            "SELECT semantic_root FROM identity_decision WHERE domain=? AND digest=?",
            params![domain, body.as_bytes()],
            |r| r.get::<_, Option<[u8; 32]>>(0),
        )
        .optional()
        .map_err(sql)?;
    if registered.is_some_and(|root| root != air.map(|air| *air.ordered_root.as_bytes())) {
        return Err(error(
            25,
            "The AIR identity differs from the registered body. Check the original identity.",
        ));
    }
    Ok(registered.is_some())
}

pub(super) fn check_head(db: &Connection, key: i64, prior: Head) -> Result<i64> {
    if head(db, key)? != prior {
        return Err(error(
            23,
            "The project head changed. Read a new snapshot before committing.",
        ));
    }
    prior
        .generation
        .checked_add(1)
        .and_then(|n| i64::try_from(n).ok())
        .ok_or_else(|| error(24, "No generation remains. Keep the prior revision."))
}

impl Store {
    /// Publish the closure only after each object is installed and independently verified.
    /// One local branch per project. Its revision number advances with its generation.
    pub fn commit(
        &mut self,
        id: ProjectId,
        expected: Option<Head>,
        change: Change<'_>,
    ) -> Result<Head> {
        if change.body.spec.kind == ObjectType::MANIFEST {
            return Err(error(
                25,
                "Publish a typed revision with its verified record.",
            ));
        }
        self.commit_validated(
            id,
            expected,
            change,
            "air-se/2",
            expected.and_then(|h| h.revision).as_slice(),
        )
    }
    pub(super) fn commit_validated(
        &mut self,
        id: ProjectId,
        expected: Option<Head>,
        change: Change<'_>,
        schema: &str,
        parents: &[RevisionId],
    ) -> Result<Head> {
        let prepared = self.prepare_commit(expected, change, &[])?;
        let domain = self.domain();
        self.reap();
        cut("before begin");
        let tx = self.db.transaction().map_err(sql)?;
        cut("after begin");
        let key = project(&tx, domain, id)?;
        let result = prepared.apply(&tx, key, self.config.room, schema, parents)?;
        finish(tx)?;
        cut("before reply");
        Ok(result)
    }

    pub(crate) fn apply_intent(
        &self,
        tx: &Connection,
        key: i64,
        prepared: Prepared<'_>,
    ) -> Result<Head> {
        let parent = prepared.prior.revision;
        prepared.apply(tx, key, self.config.room, "air-se/2", parent.as_slice())
    }

    /// Verify and hash the immutable inputs before taking the writer slot.
    pub(crate) fn prepare_commit<'a>(
        &self,
        expected: Option<Head>,
        change: Change<'a>,
        extra: &[u8],
    ) -> Result<Prepared<'a>> {
        let prior = expected.ok_or_else(|| {
            error(
                21,
                "Expected head missing. Supply the observed head or an explicit empty head.",
            )
        })?;
        check_license(change.license_id)?;
        if (change.revision_type == RevisionType::Architecture) != change.air.is_some() {
            return Err(error(
                25,
                "Supply an AIR identity exactly for architecture revisions.",
            ));
        }
        let objects = || std::iter::once(change.body).chain(change.dependencies.iter().copied());
        for object in objects() {
            self.files.durable(object)?;
        }
        let mut payload = payload(
            prior,
            change.air,
            objects().map(VerifiedObject::id),
            change.discovery,
        );
        payload.extend_from_slice(extra);
        let mut hash = blake3::Hasher::new();
        hash.update(&payload);
        hash.update(change.revision_type.name().as_bytes());
        hash.update(&[0]);
        hash.update(change.license_id.as_bytes());
        let envelope = hash.finalize();
        Ok(Prepared {
            prior,
            change,
            payload,
            envelope,
        })
    }
}

pub(crate) fn register_artifact(
    tx: &Connection,
    key: i64,
    o: VerifiedObject,
    license: &str,
) -> Result<()> {
    register_output(tx, key, o, license, false)
}

pub(crate) fn register_output(
    tx: &Connection,
    key: i64,
    o: VerifiedObject,
    license: &str,
    restricted: bool,
) -> Result<()> {
    let domain = o.domain.raw() as i64;
    let classification = if restricted { "restricted" } else { "local" };
    let written = write(
        tx,
        "artifact",
        "INSERT INTO artifact(project,domain,id,digest,media_type,classification,license_id)
                VALUES(?1,?2,?3,?3,?4,?5,?6) ON CONFLICT(project,id)
                DO UPDATE SET classification=CASE WHEN excluded.classification='restricted'
                    THEN 'restricted' ELSE artifact.classification END
                WHERE artifact.license_id=excluded.license_id",
        params![
            key,
            domain,
            o.id().as_bytes(),
            o.spec.kind.name(),
            classification,
            license
        ],
    )?;
    if written != 1 {
        return Err(license_conflict());
    }
    Ok(())
}

/// All local changes share one delivery sequence, independently of revision IDs.
pub(crate) fn next_event(tx: &Connection, key: i64) -> Result<i64> {
    let last: i64 = tx
        .query_row(
            "SELECT coalesce(max(seq),0) FROM event WHERE project=?",
            [key],
            |r| r.get(0),
        )
        .map_err(sql)?;
    last.checked_add(1)
        .ok_or_else(|| error(24, "No event sequence remains. Keep the prior revision."))
}

pub(crate) struct Prepared<'a> {
    prior: Head,
    change: Change<'a>,
    payload: Vec<u8>,
    envelope: blake3::Hash,
}
impl Prepared<'_> {
    pub(crate) fn envelope(&self) -> &[u8; 32] {
        self.envelope.as_bytes()
    }
    pub(crate) fn apply(
        self,
        tx: &Connection,
        key: i64,
        room: Room,
        schema: &str,
        parents: &[RevisionId],
    ) -> Result<Head> {
        let Self {
            prior,
            change,
            payload,
            envelope,
        } = self;
        let domain = change.body.domain.raw() as i64;
        let request = change.request.raw().to_le_bytes();
        let body = change.body.id();
        let objects = || std::iter::once(change.body).chain(change.dependencies.iter().copied());
        let registered = check_identity(tx, domain, body, change.air)?;
        if let Some(result) = replay(
            tx,
            key,
            change.request,
            change.revision_type,
            change.license_id,
            &payload,
        )? {
            return Ok(result);
        }
        let next = check_head(tx, key, prior)?;
        cut("after guard");
        let before = room.begin(tx)?;
        for o in objects() {
            register(tx, o, if o == change.body { change.air } else { None })?;
            register_artifact(tx, key, o, change.license_id)?;
        }
        if let (false, Some(air)) = (registered, change.air) {
            write(
                tx,
                "air_identity",
                "INSERT INTO air_identity VALUES(?,?,'ordered',?,?)",
                params![domain, body.as_bytes(), schema, air.ordered_root.as_bytes()],
            )?;
        }
        write(
            tx,
            "revision",
            "INSERT INTO revision VALUES(?,?,?,?,'local',unixepoch())",
            params![key, next, change.revision_type.name(), body.as_bytes()],
        )?;
        if let Some(keys) = change.discovery {
            write(
                tx,
                "execution_index",
                "INSERT INTO execution_index VALUES(?,?,?,?,?)",
                params![key, next, keys.execution, keys.subject, keys.workload],
            )?;
        }
        for (i, dep) in change.dependencies.iter().enumerate() {
            write(
                tx,
                "revision_object",
                "INSERT INTO revision_object VALUES(?,?,?,?)",
                params![key, next, i as i64, dep.id().as_bytes()],
            )?;
        }
        for parent in parents {
            write(
                tx,
                "edge",
                "INSERT INTO edge VALUES(?,?,?,'parent')",
                params![key, next, parent.raw() as i64],
            )?;
        }
        let updated = write(
            tx,
            "head",
            "INSERT INTO head VALUES(?1,'main',?2,?2)
            ON CONFLICT(project,name) DO UPDATE SET revision=?2,generation=?2 WHERE generation=?3",
            params![key, next, prior.generation as i64],
        )?;
        if updated != 1 {
            return Err(error(
                23,
                "Stale generation. Read a new snapshot before committing.",
            ));
        }
        let seq = next_event(tx, key)?;
        write(
            tx,
            "event",
            "INSERT INTO event VALUES(?1,?2,'local',?2,?3,'local','revision',?4,?5)",
            params![key, seq, request, payload, envelope.as_bytes()],
        )?;
        write(
            tx,
            "outbox",
            "INSERT INTO outbox VALUES(?,?)",
            params![key, seq],
        )?;
        write(
            tx,
            "receipt",
            "INSERT INTO receipt VALUES(?,?,?,?)",
            params![key, request, next, seq],
        )?;
        room.end(tx, before)?;
        Ok(Head::at(next as u64))
    }
}
