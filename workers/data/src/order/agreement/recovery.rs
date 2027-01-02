//! Real shard files and a fresh reader after each stop. Only the test
//! stores cursor and segment bytes here. Cut IDs are the independent fixtures.
use super::*;
use mf_types::records::OpenStream;
use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    ops::Range,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::mpsc,
    time::Duration,
};

struct Files<'a>(&'a Path);

impl StreamAccess for Files<'_> {
    fn authorize(&mut self, request: &OpenStream) -> Result<()> {
        require(request.authority == [3; 16], "the test grant")
    }

    fn verified_len(&mut self, key: ObjectId) -> Result<usize> {
        usize::try_from(fs::metadata(self.0.join(key.to_hex())).unwrap().len())
            .map_err(|_| Error::Limit)
    }
    fn read_verified(&mut self, key: ObjectId, range: Range<usize>) -> Result<Vec<u8>> {
        let data = fs::read(self.0.join(key.to_hex())).unwrap();
        require(ObjectType::BLOB.id_of(&data) == key, "the shard bytes")?;
        Ok(data[range].to_vec())
    }
}

struct Directory(PathBuf);
impl Drop for Directory {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

fn stored(root: &Path, name: &str) -> OrderRecord {
    OrderRecord::decode(&fs::read(root.join(name)).unwrap(), LIMIT).unwrap()
}

fn save(root: &Path, name: &str, record: &OrderRecord) {
    fs::write(root.join(name), record.encode(LIMIT).unwrap()).unwrap();
}

// Child and parent run the same production reader. The parent starts at
// the bytes left by the child, without any of its in-memory prefetch.
fn run(root: &Path, example: &Value, mut event: impl FnMut(String)) {
    let x = &example["inputs"];
    let plan = Plan::read(x);
    let sources = evidence(x).unwrap();
    let measured = sources.iter().map(rows).collect::<Vec<_>>();
    let inventory = inventory(&sources, &measured);
    let expected = &example["expected"];
    let cursors = expected["cursors"].as_array().unwrap();
    let positions = expected["positions"].as_array().unwrap();
    let mut files = Files(root);
    let mut at = stored(root, "cursor");
    let mut installed = stored(root, "segment");
    let mut i = match &at {
        OrderRecord::Cursor(c) => c.i as usize,
        _ => panic!(),
    };
    loop {
        let OrderRecord::Cursor(ref c) = at else {
            panic!()
        };
        let k = c.k as usize;
        let mut active = c.chain.len();
        let mut boundary = Boundary::Zero;
        if k > 0 {
            let entry = &cursors[k - 1];
            assert_eq!(at, cursor(entry));
            let cut = id(&entry["cut"]);
            let previous = cursors[..k - 1]
                .iter()
                .rev()
                .find(|e| !e["cut"].is_null())
                .map_or(Boundary::Zero, |e| Boundary::CommittedCut(id(&e["cut"])));
            let verified = plan.verify(&at, active, previous, cut).unwrap();
            let live = verified.restore(cut, id(&entry["id"]), LIMIT).unwrap();
            boundary = Boundary::CommittedCut(cut);
            if let Some(next) = plan.segments.get(active)
                && x["chain"][active]["boundary"] == c.k
            {
                let after = verified.activate(next, cut, LIMIT).unwrap();
                if installed == *next {
                    // Reopening after installation must not append it again.
                    let checked = plan
                        .verify(&after, active + 1, boundary, ObjectId::from_bytes([0; 32]))
                        .unwrap();
                    assert_eq!(checked.activate(&installed, cut, LIMIT).unwrap(), after);
                } else {
                    assert_eq!(installed, plan.segments[active - 1]);
                    installed = next.clone();
                    save(root, "segment", &installed);
                    event(format!("install-{k}"));
                }
                active += 1;
                at = after;
            } else {
                at = live;
            }
        } else {
            assert_eq!(at, cursor(&x["cursor"]));
        }
        assert_eq!(installed, plan.segments[active - 1]);
        let verified = plan
            .verify(&at, active, boundary, ObjectId::from_bytes([0; 32]))
            .unwrap();
        let inputs = pools(x, &plan.segments[..active]);
        let req = request(x, &at);
        let mut stream = verified
            .open_stream(&req, &inputs, &inventory, limits(), &mut files)
            .unwrap();
        loop {
            let Some(batch) = stream.deliver().unwrap() else {
                assert_eq!(i, positions.len());
                assert_eq!(k, cursors.len());
                return;
            };
            let delivered = &positions[i..i + batch.visits().len()];
            let draws = batch.visits().iter().map(|v| v.draw).collect::<Vec<_>>();
            let masks = delivered
                .iter()
                .map(|v| list(&v["valid"], |b| b.as_bool().unwrap()))
                .collect::<Vec<_>>();
            let masks = masks.iter().map(Vec::as_slice).collect::<Vec<_>>();
            let receipt = Receipt {
                attempt: 1,
                predecessor: boundary,
                update: num(&delivered[0]["update"]) + 1,
                positions: &draws,
                masks: &masks,
                tokens: delivered.iter().map(|v| num(&v["real"])).sum(),
            };
            batch.check_receipt(1, boundary, &receipt).unwrap();
            for visit in batch.visits() {
                assert_visit(visit, &positions[i]);
                event(format!("delivery-{i}"));
                i += 1;
            }
            let issued = stream.issued_cursor();
            let update = batch.visits()[0].draw.update as usize;
            assert_eq!(issued, cursor(&cursors[update]));
            if !cursors[update]["cut"].is_null() {
                save(root, "cursor", &issued);
                event(format!("cut-{}", update + 1));
                at = issued;
                break;
            }
        }
    }
}

fn stop_at(root: &Path, point: &str) {
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "order::agreement::recovery::restart_from_files",
            "--nocapture",
        ])
        .current_dir(root)
        .env("MF_DATA_READER_STOP", point)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let barrier = child.stdin.take().unwrap();
    let pipe = child.stdout.take().unwrap();
    let (send, receive) = mpsc::channel();
    let reader = std::thread::spawn(move || {
        for line in BufReader::new(pipe)
            .lines()
            .map_while(std::result::Result::ok)
        {
            if line == "reader stopped" {
                let _ = send.send(());
                break;
            }
        }
    });
    let reached = receive.recv_timeout(Duration::from_secs(20));
    let stopped = child.kill();
    if stopped.is_err() {
        drop(barrier);
    }
    let status = child.wait().unwrap();
    reader.join().unwrap();
    assert!(reached.is_ok(), "reader missed {point}: {status}");
    stopped.unwrap();
    assert!(!status.success());
    #[cfg(unix)]
    assert_eq!(
        std::os::unix::process::ExitStatusExt::signal(&status),
        Some(9)
    );
}

#[test]
fn restart_from_files() {
    if let Ok(stop) = std::env::var("MF_DATA_READER_STOP") {
        let example = serde_json::from_slice(&fs::read("example").unwrap()).unwrap();
        run(Path::new("."), &example, |point| {
            if point == stop {
                println!("\nreader stopped");
                std::io::stdout().flush().unwrap();
                std::io::stdin().read_exact(&mut [0]).unwrap();
                panic!("unexpected continuation");
            }
        });
        panic!("reader did not reach {stop}");
    }
    let mut stops = 0;
    for example in cases()
        .filter(|e| e["inputs"]["recovery"] == true || e["case"] == "pad" || e["case"] == "unequal")
    {
        let x = &example["inputs"];
        let path = std::env::temp_dir().join(format!("mf-reader-{}-{stops}", std::process::id()));
        fs::create_dir(&path).unwrap();
        let dir = Directory(path);
        let root = &dir.0;
        fs::write(root.join("example"), serde_json::to_vec(&example).unwrap()).unwrap();
        for src in evidence(x).unwrap() {
            for shard in src.manifest.shards {
                let key = ObjectId::from_bytes(shard.content);
                fs::write(root.join(key.to_hex()), blob(x, key)).unwrap();
            }
        }
        let plan = Plan::read(x);
        let zero = cursor(&x["cursor"]);
        let mut saved = &x["cursor"];
        let mut active = 0;
        let mut check = |point: String, expected: &Value, segment: usize| {
            save(root, "cursor", &zero);
            save(root, "segment", &plan.segments[0]);
            stop_at(root, &point);
            assert_eq!(stored(root, "cursor"), cursor(expected));
            assert_eq!(stored(root, "segment"), plan.segments[segment]);
            run(root, &example, |_| {});
            stops += 1;
        };
        let mut position = 0;
        for end in example["expected"]["cursors"].as_array().unwrap() {
            while position < num(&end["i"]) {
                check(format!("delivery-{position}"), saved, active);
                position += 1;
            }
            if !end["cut"].is_null() {
                saved = end;
                check(format!("cut-{}", end["k"]), saved, active);
                if x["chain"][active + 1]["boundary"] == end["k"] {
                    active += 1;
                    check(format!("install-{}", end["k"]), saved, active);
                }
            }
        }
    }
    assert_eq!(stops, 231);
}
