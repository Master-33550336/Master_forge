use super::*;
use mf_types::records::{NonEmpty, OpenStream};
use std::ops::Range;

pub(super) struct Access<'a> {
    x: &'a Value,
    calls: usize,
    pub(super) deny: Option<usize>,
    pub(super) reads: usize,
    fetched: usize,
    short: bool,
    blocked: bool,
}

impl<'a> Access<'a> {
    pub(super) fn new(x: &'a Value) -> Self {
        Self {
            x,
            calls: 0,
            deny: None,
            reads: 0,
            fetched: 0,
            short: false,
            blocked: false,
        }
    }
}
impl StreamAccess for Access<'_> {
    fn authorize(&mut self, request: &OpenStream) -> Result<()> {
        self.calls += 1;
        self.blocked = self.deny == Some(self.calls);
        require(
            request.authority == [3; 16] && self.deny != Some(self.calls),
            "the current fixture grant",
        )
    }

    fn verified_len(&mut self, key: ObjectId) -> Result<usize> {
        Ok(blob(self.x, key).len())
    }
    fn read_verified(&mut self, key: ObjectId, range: Range<usize>) -> Result<Vec<u8>> {
        assert!(!self.blocked);
        self.reads += 1;
        self.fetched += range.len();
        assert!(range.len() <= mf_wire::MAX_PART_BYTES);
        let mut bytes = blob(self.x, key)[range].to_vec();
        if self.short {
            bytes.pop();
        }
        Ok(bytes)
    }
}

pub(super) fn request(x: &Value, at: &OrderRecord) -> OpenStream {
    let OrderRecord::Cursor(c) = at else { panic!() };
    OpenStream {
        manifests: NonEmpty(list(&x["manifest_ids"], |v| *id(v).as_bytes())),
        sampler: *c.program.as_bytes(),
        seed: c.seed,
        cursor: *at.id(LIMIT).unwrap().as_bytes(),
        authority: [3; 16],
    }
}

#[test]
fn stream_binds_request_before_prefetch_and_rechecks_on_release() {
    let row = cases().next().unwrap();
    let x = &row["inputs"];
    let plan = Plan::read(x);
    let at = cursor(&x["cursor"]);
    let verified = plan
        .verify(&at, 1, Boundary::Zero, ObjectId::from_bytes([0; 32]))
        .unwrap();
    let sources = evidence(x).unwrap();
    let rows = sources.iter().map(rows).collect::<Vec<_>>();
    let inventory = inventory(&sources, &rows);
    let inputs = pools(x, &plan.segments);
    let req = request(x, &at);
    assert!(OpenStream::decode(&0u64.to_le_bytes(), LIMIT, DEPTH).is_err());
    for option in 0..6 {
        let mut changed = req.clone();
        match option {
            0 => changed.authority[0] ^= 1,
            1 => changed.cursor[0] ^= 1,
            2 => changed.sampler[0] ^= 1,
            3 => changed.seed ^= 1,
            4 => changed.manifests.0[0][0] ^= 1,
            _ => changed.manifests.0.reverse(),
        }
        let mut access = Access::new(x);
        assert!(
            verified
                .open_stream(&changed, &inputs, &inventory, limits(), &mut access)
                .is_err()
        );
        assert_eq!(access.reads, 0);
    }
    for deny in [2, 3, 4, 5] {
        let mut access = Access::new(x);
        access.deny = Some(deny);
        let mut stream = verified
            .open_stream(&req, &inputs, &inventory, limits(), &mut access)
            .unwrap();
        if deny > 3 {
            stream.deliver().unwrap().unwrap();
        }
        let before = stream.issued_cursor();
        assert!(stream.deliver().is_err());
        assert_eq!(before, stream.issued_cursor());
        assert!(stream.deliver().is_err());
        assert_eq!(access.calls, deny);
        assert_eq!(access.reads == 0, deny == 2);
    }
}

#[test]
fn prefetch_counts_the_queue_and_one_live_range_before_issue() {
    let row = cases().find(|r| r["case"] == "fixed").unwrap();
    let x = &row["inputs"];
    let plan = Plan::read(x);
    let at = cursor(&x["cursor"]);
    let verified = plan
        .verify(&at, 1, Boundary::Zero, ObjectId::from_bytes([0; 32]))
        .unwrap();
    let sources = evidence(x).unwrap();
    let rows = sources.iter().map(rows).collect::<Vec<_>>();
    let inventory = inventory(&sources, &rows);
    let inputs = pools(x, &plan.segments);
    let req = request(x, &at);
    let expected = row["expected"]["positions"].as_array().unwrap();
    for depth in 2..=4 {
        let positions = expected
            .iter()
            .take_while(|v| num(&v["update"]) < depth as u64);
        let payload = positions
            .clone()
            .map(|v| bytes(&v["data"]).len())
            .sum::<usize>();
        let held = depth * size_of::<Batch>() + positions.count() * size_of::<Visit>() + payload;
        // Whole records have no separate target list. One more byte
        // permits the last verified range to be copied a byte at a time.
        for extra in [0, 1] {
            let mut access = Access::new(x);
            let budget = ReaderLimits {
                prefetch: depth,
                bytes: held + extra,
                ..limits()
            };
            let mut stream = verified
                .open_stream(&req, &inputs, &inventory, budget, &mut access)
                .unwrap();
            if extra == 0 {
                assert!(
                    matches!(stream.deliver(), Err(Error::Limit)),
                    "depth {depth}"
                );
                assert_eq!(stream.issued_cursor(), at);
                assert!(stream.deliver().is_err());
            } else {
                let batch = stream.deliver().unwrap().unwrap();
                assert_eq!(batch.visits().len(), 4);
                assert_eq!(
                    stream.issued_cursor(),
                    cursor(&row["expected"]["cursors"][0])
                );
                assert_eq!(access.fetched, payload);
            }
        }
    }
    let mut access = Access::new(x);
    access.short = true;
    let mut stream = verified
        .open_stream(&req, &inputs, &inventory, limits(), &mut access)
        .unwrap();
    assert!(stream.deliver().is_err());
    assert_eq!(stream.issued_cursor(), at);
    assert!(stream.deliver().is_err());
    assert_eq!(access.reads, 1);
}
