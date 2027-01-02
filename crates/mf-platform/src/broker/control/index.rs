//! Positions only. Values still come from the verified chain, in the
//! caller's transaction, and callers still check current authority.
use super::*;

#[derive(Default)]
pub(super) struct Index {
    stages: BTreeMap<Digest, i64>,
    receipts: BTreeMap<(Digest, String), BTreeMap<Digest, i64>>,
}
fn body_key(request: &[u8], body: &[u8]) -> Digest {
    // The old lookup ignored the time field only for calls with an actor.
    let timed = operation(request).is_some_and(|name| request.get(8 + name.len()) == Some(&1));
    *blake3::hash(if timed {
        body.get(16..).unwrap_or_default()
    } else {
        body
    })
    .as_bytes()
}
impl Index {
    pub(super) fn add(&mut self, seq: i64, request: &[u8], body: &[u8], answer: &Answered) {
        if answer.outcome == "Done"
            && operation(request) == Some(Operation::StageIntent.name())
            && let Some((id, _)) = answer.result.split_first_chunk::<32>()
        {
            self.stages.entry(*id).or_insert(seq);
        }
        if !matches!(
            answer.outcome.as_str(),
            "Done" | "Closed" | "Held" | "Opened" | "Stopped"
        ) {
            return;
        }
        self.receipts
            .entry((*blake3::hash(request).as_bytes(), answer.outcome.clone()))
            .or_default()
            .entry(body_key(request, body))
            .or_insert(seq);
    }
    pub(super) fn receipt(&self, entry: &Entry, given: &str) -> Result<Option<i64>> {
        #[cfg(test)]
        work::count(2);
        let key = (*blake3::hash(&entry.request).as_bytes(), given.to_owned());
        self.receipts
            .get(&key)
            .map(|bodies| {
                bodies
                    .get(&body_key(&entry.request, &entry.body))
                    .copied()
                    .ok_or(Error::Conflict)
            })
            .transpose()
    }
    pub(super) fn stage(&self, id: ObjectId) -> Option<i64> {
        #[cfg(test)]
        work::count(2);
        self.stages.get(id.as_bytes()).copied()
    }
}

impl Control {
    pub(in crate::broker) fn receipt<T: Outcome>(
        &self,
        db: &Connection,
        entry: &Entry,
        given: &str,
    ) -> Result<Option<T>> {
        let Some(seq) = self.index.borrow().receipt(entry, given)? else {
            return Ok(None);
        };
        let name = operation(&entry.request).ok_or(Error::RecoveryOnly)?;
        let start = if entry.request.get(8 + name.len()) == Some(&1) {
            16
        } else {
            0
        };
        let answer=db.query_row(
            "SELECT outcome,result FROM chain WHERE seq=? AND request=? AND outcome=? AND coalesce(substr(body,?),x'')=?",
            params![seq,entry.request,given,start as i64+1,&entry.body[start..]], |r|answered(r,0)
        ).optional()?.ok_or(Error::RecoveryOnly)?;
        answer
            .recover(name)
            .and_then(std::result::Result::ok)
            .map(Some)
            .ok_or(Error::RecoveryOnly)
    }

    pub(in crate::broker) fn staged(
        &self,
        db: &Connection,
        id: ObjectId,
    ) -> Result<Option<StagedIntent>> {
        let Some(seq) = self.index.borrow().stage(id) else {
            return Ok(None);
        };
        #[cfg(test)]
        crate::store::cut("stage index hit");
        let name = Operation::StageIntent.name();
        let (request,answer)=db.query_row(
            "SELECT request,outcome,result FROM chain WHERE seq=? AND outcome='Done' AND substr(result,1,32)=?",
            params![seq,id.as_bytes()],|r|Ok((r.get::<_,Vec<u8>>(0)?,answered(r,1)?))
        ).optional()?.ok_or(Error::RecoveryOnly)?;
        if operation(&request) != Some(name) {
            return Err(Error::RecoveryOnly);
        }
        answer
            .recover(name)
            .and_then(std::result::Result::ok)
            .map(Some)
            .ok_or(Error::RecoveryOnly)
    }
}
