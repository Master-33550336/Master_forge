//! A command refers to an immutable, already staged project artifact.
use super::*;
use crate::store::{self, Change, Head, RevisionType};
use mf_types::{Intent, ObjectType, ProjectId, VERSION};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StagedIntent {
    pub object: ObjectId,
    pub revision_type: String,
    pub license_id: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReceiptLookup {
    pub receipt: Option<[u8; 68]>,
}

fn receipt(
    db: &Connection,
    key: Option<i64>,
    project: ProjectId,
    request: RequestId,
) -> Result<Option<[u8; 68]>> {
    Ok(db
        .query_row(
            "SELECT r.revision,v.body FROM receipt r
        JOIN event e USING(project,seq,request)
        JOIN revision v ON v.project=r.project AND v.id=r.revision
        WHERE r.project=? AND r.request=? AND e.kind='revision'",
            params![key, request.raw().to_le_bytes()],
            |row| {
                let mut out = [0; 68];
                out[..4].copy_from_slice(&VERSION.to_le_bytes());
                out[4..12].copy_from_slice(&project.raw().to_le_bytes());
                out[12..28].copy_from_slice(&request.raw().to_le_bytes());
                out[28..36].copy_from_slice(&row.get::<_, i64>(0)?.to_le_bytes());
                out[36..].copy_from_slice(&row.get::<_, [u8; 32]>(1)?);
                Ok(out)
            },
        )
        .optional()?)
}
impl Broker {
    pub(super) fn project(&self, db: &Connection) -> Result<Option<i64>> {
        Ok(store::project_key(
            db,
            self.scope.domain.raw() as i64,
            self.scope.project,
        )?)
    }
    /// Only a verified legacy prefix may still need its project.
    pub(super) fn write_project(&self, db: &Connection) -> Result<i64> {
        if let Some(key) = self.project(db)? {
            return Ok(key);
        }
        if !db.query_row("SELECT EXISTS(SELECT 1 FROM prefix)", [], |r| {
            r.get::<_, bool>(0)
        })? {
            return Err(Error::MissingProject);
        }
        let key = Store::insert_project(db, self.scope.domain.raw() as i64, self.scope.project)?;
        // The listing becomes visible at creation. Its generation is the
        // latest acceptance, including one made in this transaction.
        if let Some((request, binding)) = db
            .query_row(
                "SELECT request,binding FROM decision WHERE action='Accepted' ORDER BY seq DESC LIMIT 1",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?
        {
            decision_event(db, key, request, binding)?;
        }
        Ok(key)
    }
    /// Register one verified blob. A repeat cannot change its type or licence.
    pub fn stage_intent(
        &mut self,
        c: Call,
        bytes: &[u8],
        kind: RevisionType,
        license: &str,
    ) -> Result<ObjectId> {
        let id = ObjectType::BLOB.id_of(bytes);
        let (known, legacy) = self.preflight(|db| {
            check(db, c, Right::WriteNew)?;
            store::check_license(license).map_err(|_| Error::InvalidLicense)?;
            // Architecture revisions require a verified AIR closure.
            if kind == RevisionType::Architecture {
                return Err(Error::Conflict);
            }
            Ok((
                self.control()?.staged(db, id)?.is_some(),
                self.project(db)?.is_none(),
            ))
        })?;
        let proposed = StagedIntent {
            object: id,
            revision_type: kind.name().into(),
            license_id: license.into(),
        };
        let entry = Entry::new(Operation::StageIntent, Some(c), id.as_bytes())
            .with(kind.name())
            .with(license);
        let mut objects = vec![];
        if !known {
            let row = entry.row(&Answered::of("Done", &proposed));
            objects = self
                .store
                .stage_all(std::iter::once(bytes), |growth| {
                    growth.rows("project", 1)?;
                    if legacy {
                        growth.rows("event", 1)?;
                    }
                    growth.long_rows("artifact", 1, row)?;
                    growth.long_row("chain", row)
                })?
                .map_err(Error::CatalogFull)?;
        }
        let result = self.control()?.update(&self.store.db, &entry, |db| {
            check(db, c, Right::WriteNew)?;
            if let Some(prior) = self.control()?.staged(db, id)? {
                return if prior == proposed {
                    Ok(prior)
                } else {
                    Err(Error::Conflict)
                };
            }
            let object = *objects.first().ok_or(Error::Conflict)?;
            let key = self.write_project(db)?;
            Store::retain(db, object)?;
            store::register_artifact(db, key, object, license)?;
            Ok(proposed)
        });
        self.take_back(&result, &objects);
        result.map(|v| v.object)
    }

    /// The amount identifies the command. It does not post a ledger charge.
    pub fn commit_intent(&mut self, c: Call, i: &Intent) -> Result<[u8; 68]> {
        if i.project != self.scope.project {
            return Err(Error::NotFound);
        }
        let db = &self.store.db;
        let control = self.control()?;
        let (key, staged, body) = control.verified(db, |db| {
            check(db, c, Right::WriteNew)?;
            let key = self.project(db)?;
            let staged = control.staged(db, i.object)?;
            let body = match (&staged, key) {
                (Some(stage), Some(key)) => Some(
                    self.store
                        .staged_blob(key, i.object, &stage.license_id)
                        .map_err(|_| Error::Unstaged)?,
                ),
                _ => None,
            };
            Ok((key, staged, body))
        })?;
        let amount = mf_wire::amount_bytes(i.amount);
        let entry = Entry::new(
            Operation::CommitIntent,
            Some(c),
            &i.request.raw().to_le_bytes(),
        )
        .with(i.project.raw().to_le_bytes())
        .with(i.if_match.raw().to_le_bytes())
        .with(i.object.as_bytes())
        .with(amount);
        let prior = Head {
            generation: i.if_match.raw(),
            revision: (i.if_match.raw() != 0).then_some(i.if_match),
        };
        let prepared = match (&staged, body) {
            (Some(stage), Some(body)) => {
                let kind = RevisionType::named(&stage.revision_type).ok_or(Error::Unstaged)?;
                let change = Change {
                    request: i.request,
                    revision_type: kind,
                    license_id: &stage.license_id,
                    body,
                    dependencies: &[],
                    air: None,
                    discovery: None,
                };
                Some(
                    self.store
                        .prepare_commit(Some(prior), change, &amount)
                        .map_err(|_| Error::Unstaged)?,
                )
            }
            _ => None,
        };
        self.available()?;
        control.update(db, &entry, |tx| {
            check(tx, c, Right::WriteNew)?;
            // Non-accepting and legacy decisions need not have an event.
            if tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM decision WHERE request=?)",
                [i.request.raw().to_le_bytes()],
                |r| r.get::<_, bool>(0),
            )? {
                return Err(Error::Conflict);
            }
            let project = self.write_project(tx)?;
            let seen = tx
                .query_row(
                    "SELECT kind,envelope_hash FROM event
                 WHERE project=? AND origin='local' AND request=?",
                    params![project, i.request.raw().to_le_bytes()],
                    |r| Ok((r.get::<_, String>(0)?, r.get::<_, [u8; 32]>(1)?)),
                )
                .optional()?;
            if let Some((kind, hash)) = seen {
                if kind != "revision" || prepared.as_ref().is_none_or(|p| *p.envelope() != hash) {
                    return Err(Error::Conflict);
                }
                check(tx, c, Right::Read)?;
            }
            let prepared = prepared.ok_or(Error::Unstaged)?;
            if key != Some(project) || self.control()?.staged(tx, i.object)? != staged {
                return Err(Error::Conflict);
            }
            self.store
                .apply_intent(tx, project, prepared)
                .map_err(|e| match e.code.get() {
                    6022 | 6023 => Error::Conflict,
                    _ => e.into(),
                })?;
            receipt(tx, Some(project), i.project, i.request)?.ok_or(Error::Unavailable)
        })
    }

    pub fn receipt_of(
        &self,
        c: Call,
        project: ProjectId,
        request: RequestId,
    ) -> Result<Option<[u8; 68]>> {
        self.project_read(
            c,
            project,
            Operation::ReceiptOf,
            &request.raw().to_le_bytes(),
            |db, key| {
                Ok(ReceiptLookup {
                    receipt: receipt(db, key, project, request)?,
                })
            },
        )
        .map(|r| r.receipt)
    }
}
