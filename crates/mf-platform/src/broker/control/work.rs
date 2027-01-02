//! Per-thread counters for the real writer work, independent of elapsed time.
use super::*;
thread_local! {
    pub(crate) static BRANCHES: Slot<usize> = const { Slot::new(0) };
    static WORK: Slot<[usize; 3]> = const { Slot::new([0; 3]) };
}
pub(super) fn count(column: usize) {
    WORK.with(|w| {
        let mut values = w.get();
        values[column] += 1;
        w.set(values);
    });
}
pub(crate) fn take() -> [usize; 3] {
    WORK.with(Slot::take)
}

impl Broker {
    // A bulk access history followed by state-preserving entries, all
    // linked to the actual catalog. Reopen before measuring any operation.
    pub(crate) fn history(&mut self, rows: i64, caller: Call) {
        let previous = self.position().unwrap();
        let db = &mut self.store.db;
        let tx = db.transaction().unwrap();
        let mut insert_access = tx
            .prepare(
                "INSERT INTO access_log(actor,grant_id,at_ms,operation,allowed)
             VALUES(?,?,?,'RIGHT_READ',1)",
            )
            .unwrap();
        for _ in 0..rows {
            insert_access
                .execute(params![
                    caller.actor.bytes(),
                    caller.grant.to_le_bytes(),
                    caller.now.to_be_bytes()
                ])
                .unwrap();
        }
        drop(insert_access);
        let state = state::scan(&tx).unwrap().tree.root();
        let mut digest = previous.digest;
        let answer = Answered::of("Done", &());
        for sequence in previous.sequence + 1..rows {
            let entry = Entry::new(Operation::Effect, None, &sequence.to_le_bytes());
            digest = link(
                state::LINK,
                digest,
                sequence,
                &entry.request,
                &entry.body,
                &answer,
                state,
            );
            insert(&tx, sequence, &entry, &answer, state, digest).unwrap();
        }
        tx.commit().unwrap();
        self.control()
            .unwrap()
            .save(
                Position {
                    sequence: rows - 1,
                    digest,
                },
                &[],
                false,
            )
            .unwrap();
    }
}

// Reframe a real catalog with a specified last link. This tests the
// format rule even when the link and authority agree with each other.
impl Broker {
    pub(crate) fn flat_tip(&self, context: &str) {
        let db = &self.store.db;
        let seq = self.position().unwrap().sequence;
        let previous = db
            .query_row("SELECT digest FROM chain WHERE seq=?", [seq - 1], |r| {
                r.get(0)
            })
            .unwrap();
        let digest = reframe(db, context, previous, seq, snapshot(db).unwrap());
        self.control()
            .unwrap()
            .save(
                Position {
                    sequence: seq,
                    digest,
                },
                &[],
                false,
            )
            .unwrap();
    }
    pub(crate) fn old_grants(&self) -> Position {
        let control = self.control().unwrap();
        let mut digest = control.identity;
        // Flat snapshots from the original grant fixture, before the switch.
        for seq in 0..=27 {
            let state = match seq {
                0 => "8ed5d28824c062d93ece4e453bbfdda6f110a4487638310a5fa9267838b16a0e",
                1 => "d2f2550625d0ad6a2f16c5d1a3d813c578adf8b1a324b43d9d1d06b7e5d91167",
                2 => "9e06d0f7cba82c2437ed0e65444ee5419be520a7b29d4fa00d097c96b6dedda4",
                3..=26 => "0dc4dcc141c60ec660514429a363c4cfd21597d2f6dbac3ae86945e6daa0f83e",
                _ => "419b00db1dcafbdb363d2964d52ee115b49cd08b4a731215322e342551c0caa0",
            };
            digest = reframe(
                &self.store.db,
                "mf-platform control link 2",
                digest,
                seq,
                *blake3::Hash::from_hex(state).unwrap().as_bytes(),
            );
        }
        let tip = Position {
            sequence: 27,
            digest,
        };
        control.save(tip, &[], false).unwrap();
        tip
    }
}
fn reframe(db: &Connection, context: &str, previous: Digest, seq: i64, state: Digest) -> Digest {
    let digest = db
        .query_row(
            "SELECT request,body,outcome,result FROM chain WHERE seq=?",
            [seq],
            |r| {
                let mut h = blake3::Hasher::new_derive_key(context);
                h.update(&previous).update(&seq.to_le_bytes());
                part(&mut h, &r.get::<_, Vec<u8>>(0)?);
                h.update(blake3::hash(&r.get::<_, Vec<u8>>(1)?).as_bytes());
                let answer = answered(r, 2)?;
                part(&mut h, answer.outcome.as_bytes());
                part(&mut h, &answer.result);
                Ok(*h.update(&state).finalize().as_bytes())
            },
        )
        .unwrap();
    db.execute(
        "UPDATE chain SET state=?,digest=? WHERE seq=?",
        params![state, digest, seq],
    )
    .unwrap();
    digest
}

impl Broker {
    pub(crate) fn compare_indexes(&self) {
        let db = &self.store.db;
        let control = self.control().unwrap();
        control.verify(db).unwrap();
        let index = control.index.borrow();
        let mut query = db
            .prepare("SELECT request,body,outcome,result FROM chain ORDER BY seq")
            .unwrap();
        let mut rows = query.query([]).unwrap();
        while let Some(row) = rows.next().unwrap() {
            let request: Vec<u8> = row.get(0).unwrap();
            let name = operation(&request).unwrap();
            let op = Operation::named(name).unwrap();
            let answer = answered(row, 2).unwrap();
            if op == Operation::StageIntent && answer.outcome == "Done" {
                let id = ObjectId::from_bytes(answer.result[..32].try_into().unwrap());
                let mut stages=db.prepare("SELECT seq,request FROM chain WHERE outcome='Done' AND substr(result,1,32)=? ORDER BY seq").unwrap();
                let mut candidates = stages.query([id.as_bytes()]).unwrap();
                let mut first = None;
                while let Some(candidate) = candidates.next().unwrap() {
                    if operation(&candidate.get::<_, Vec<u8>>(1).unwrap()) == Some(name) {
                        first = Some(candidate.get(0).unwrap());
                        break;
                    }
                }
                assert_eq!(index.stage(id), first);
            }
            let start = if request[8 + name.len()] == 1 { 16 } else { 0 };
            let mut entry = Entry {
                operation: op,
                request,
                body: row.get(1).unwrap(),
            };
            let given = match answer.outcome.as_str() {
                "Stopped" | "Opened" | "Closed" | "Held" => &answer.outcome,
                _ => "Done",
            };
            for _ in 0..2 {
                let scan=db.query_row(
                    "SELECT seq,coalesce(substr(body,?3),x'')=?4 AS same FROM chain WHERE request=?1 AND outcome=?2 ORDER BY same DESC,seq LIMIT 1",
                    params![entry.request,given,start as i64+1,&entry.body[start..]],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,bool>(1)?))
                ).optional().unwrap();
                let expected = match scan {
                    Some((_, false)) => Err(Error::Conflict),
                    Some((seq, true)) => Ok(Some(seq)),
                    None => Ok(None),
                };
                assert_eq!(index.receipt(&entry, given), expected);
                entry.body.push(0);
            }
        }
    }
}
