use super::*;
use crate::{
    store::{self, ObjectSpec},
    supervisor::Output,
};
use mf_types::{Bytes, ObjectType, records::QuarantineShard};
use mf_wire::record::NamedObject;

impl Broker {
    /// Install one verified worker output. The handler supplies the expected
    /// declaration and the read restriction. Reinstalling can only raise it.
    pub fn install_output(
        &mut self,
        c: Call,
        output: &mut Output,
        item: &NamedObject,
        restricted: bool,
        license: &str,
    ) -> Result<ObjectId> {
        self.ready()?;
        check(&self.store.db, c, Right::WriteNew)?;
        store::check_license(license).map_err(|_| Error::InvalidLicense)?;
        if item.name() == QuarantineShard::NAME && !restricted {
            return Err(Error::UnrestrictedQuarantine);
        }
        let (id, input) = output.staged(item.name()).map_err(|_| Error::Unstaged)?;
        let spec = ObjectSpec {
            kind: ObjectType::BLOB,
            expected: id,
            length: Bytes::new(item.length.ok_or(Error::OutputMismatch)?),
        };
        let entry = Entry::new(Operation::InstallOutput, Some(c), id.as_bytes())
            .with(item.name())
            .with(item.object())
            .with(spec.length.get().to_le_bytes())
            .with([u8::from(restricted)])
            .with(license);
        let project = self.project(&self.store.db)?;
        let row = entry.row(&Answered::of("Done", &id));
        let object = self
            .store
            .stage_output(project, spec, input, |growth| {
                if project.is_none() {
                    growth.rows("project", 1)?;
                    growth.rows("event", 1)?;
                }
                growth.long_rows("artifact", 1, row)?;
                growth.long_row("chain", row)
            })
            .map_err(|e| match e.code.get() {
                6004 => Error::OutputMismatch,
                _ => e.into(),
            })?
            .map_err(Error::CatalogFull)?;

        let result = self.write(c, Right::WriteNew, &entry, |db| {
            if object.id().as_bytes() != item.object() {
                return Err(Error::OutputMismatch);
            }
            let key = self.write_project(db)?;
            let pinned: bool = db.query_row(
                "SELECT EXISTS(SELECT 1 FROM pin WHERE domain=? AND digest=?)",
                params![self.scope.domain.raw() as i64, id.as_bytes()],
                |r| r.get(0),
            )?;
            if !pinned {
                Store::retain(db, object)?;
            }
            store::register_output(db, key, object, license, restricted).map_err(|e| {
                match e.code.get() {
                    6028 => Error::Conflict,
                    _ => e.into(),
                }
            })?;
            Ok(id)
        });
        if result.is_err() {
            self.store.unstage(&[object])?;
        }
        result
    }
}
