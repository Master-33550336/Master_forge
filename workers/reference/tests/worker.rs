use mf_types::{ObjectType, RequestId};
use mf_wire::{record::*, *};
use std::{
    fs,
    io::Write,
    process::{Command, Stdio},
};
const SUB: &[u8] = include_bytes!("sub.air");
const TUPLE: &[u8] = include_bytes!("tuple.air");
const SCAN: &[u8] = include_bytes!("scan.air");
const NESTED: &[u8] = include_bytes!("nested-call-64.air");
const DEEPER: &[u8] = include_bytes!("nested-call-65.air");

fn run(kinds: &[CallKind], broken: &str) -> Vec<Message> {
    let design = match broken {
        "tuple" => TUPLE,
        "scan" => SCAN,
        "nested" => NESTED,
        "deeper" => DEEPER,
        _ => SUB,
    };
    let id = ObjectType::AIR_SEGMENT.id_of(design);
    let root = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("{}-{broken}", std::process::id()));
    fs::create_dir_all(&root).unwrap();
    let path = root.join(id.to_hex());
    let mut length = design.len() as u64;
    match broken {
        "directory" => {
            fs::create_dir(&path).unwrap();
            length = fs::metadata(&path).unwrap().len();
        }
        #[cfg(unix)]
        "symlink" => {
            fs::write(root.join("target.air"), SUB).unwrap();
            std::os::unix::fs::symlink("target.air", &path).unwrap();
            length = fs::symlink_metadata(&path).unwrap().len();
        }
        "digest" => {
            let mut changed = SUB.to_vec();
            changed[12] ^= 1;
            fs::write(path, changed).unwrap();
        }
        _ => {
            fs::write(path, design).unwrap();
            if broken == "length" {
                length += 1;
            }
        }
    }
    let codec = Codec::new(MAX_BYTES, MAX_DEPTH, ALL).unwrap();
    // The first thread of a program has another stack on each system. Here it is
    // smaller than on any of them.
    let mut program = Command::new(env!("CARGO_BIN_EXE_mf-reference"));
    if cfg!(unix) && broken == "nested" {
        program = Command::new("/bin/sh");
        program.args(["-c", "ulimit -s 512 && exec \"$0\""]);
        program.arg(env!("CARGO_BIN_EXE_mf-reference"));
    }
    let mut child = program
        .current_dir(&root)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut pipe = child.stdin.take().unwrap();
    let mut send = |body| {
        codec
            .send(
                &mut pipe,
                Frame {
                    request: RequestId::from_raw(5),
                    body,
                },
            )
            .unwrap()
    };
    send(Message::Assignment(Assignment {
        attempt: Some(41),
        epoch: Some(3),
        lease: Some(1),
        grant: Some(vec![1; 16]),
        program: Some(vec![1; 32]),
        deadline_ms: Some(u64::MAX),
        limits: if matches!(broken, "memory" | "time" | "sufficient") {
            vec![
                Charge {
                    meter: Some(Meter::WallNanoseconds as i32),
                    amount: Some(if broken == "time" { 1 } else { 60_000_000_000 }),
                },
                Charge {
                    meter: Some(Meter::MemoryBytes as i32),
                    amount: Some(if broken == "memory" { 1 } else { 1 << 20 }),
                },
            ]
        } else {
            vec![]
        },
        inputs: vec![NamedObject {
            name: Some("design".into()),
            object: Some(id.as_bytes().to_vec()),
            length: Some(length),
        }],
        ..Default::default()
    }));
    for (i, &kind) in kinds.iter().enumerate() {
        let mut call = Call {
            attempt: Some(if broken == "attempt" { 99 } else { 41 }),
            sequence: Some(if broken == "gap" { 2 } else { i as u64 + 1 }),
            kind: Some(kind as i32),
            ..Default::default()
        };
        if kind == CallKind::Load {
            call.artifact = Some(id.as_bytes().to_vec())
        }
        if kind == CallKind::Run {
            call.seed = Some(9);
            call.repeats = Some(match broken {
                "zero" => 0,
                "single" => 1,
                _ => 2,
            });
            let val = |name: &str, x: f32| Value {
                name: Some(name.into()),
                element: Some(ElementType::F32 as i32),
                shape: vec![1, 2],
                words: Some(x.to_le_bytes().repeat(2)),
            };
            call.inputs = vec![
                val("weight.1", 0.25),
                val(
                    if broken == "name" {
                        "unknown"
                    } else {
                        "input.0"
                    },
                    0.5,
                ),
            ];
            if broken == "nonfinite" {
                call.inputs[1] = val("input.0", f32::INFINITY);
            }
            if matches!(broken, "tuple" | "nested") {
                call.inputs = vec![val("input.0", 0.75)];
                if broken == "tuple" {
                    call.inputs.push(val("input.1", 0.25))
                }
                for v in &mut call.inputs {
                    v.shape = vec![1];
                    v.words.as_mut().unwrap().truncate(4);
                }
            }
        }
        send(Message::Call(call));
    }
    if broken == "cut" {
        pipe.write_all(&[3, 0]).unwrap()
    }
    drop(pipe);
    let mut output = child.stdout.take().unwrap();
    let mut replies = vec![];
    while let Some(f) = codec.receive(&mut output).unwrap() {
        replies.push(f.body)
    }
    assert!(child.wait().unwrap().success());
    fs::remove_dir_all(root).unwrap();
    assert!(matches!(replies.last(), Some(Message::Final(_))));
    assert_eq!(
        replies
            .iter()
            .filter(|x| matches!(x, Message::Final(_)))
            .count(),
        1
    );
    replies
}
#[test]
fn two_processes_and_repeats() {
    use CallKind::*;
    let results = run(&[Load, Run, Report, Run, Unload], "reference");
    let candidate = run(&[Load, Run, Report, Run, Unload], "candidate");
    assert_eq!(results.len(), candidate.len());
    for (a, b) in results.iter().zip(&candidate) {
        if !matches!(a, Message::Heartbeat(_)) {
            assert_eq!(a, b)
        }
    }
    let [
        Message::Capture(a),
        Message::Capture(b),
        Message::Heartbeat(h),
        Message::Capture(c),
        Message::Capture(d),
        Message::Final(f),
    ] = results.as_slice()
    else {
        panic!("{results:?}")
    };
    assert_eq!(
        [
            a.sequence(),
            b.sequence(),
            h.sequence(),
            c.sequence(),
            d.sequence(),
            f.sequence()
        ],
        [1, 2, 3, 4, 5, 6]
    );
    for (i, c) in [a, b, c, d].iter().enumerate() {
        assert_eq!(
            (c.case(), c.repeat(), c.seed()),
            ((i / 2) as u64, (i % 2) as u32, 9)
        );
        assert_eq!(c.outputs[0].name(), "out.0");
        assert_eq!(c.outputs[0].words(), 0.25f64.to_le_bytes().repeat(2));
        assert_eq!(c.outputs[0].element(), ElementType::F64);
    }
    assert_eq!(f.outcome(), Outcome::Complete);
}
#[test]
fn terminal_outcomes() {
    use CallKind::*;
    for (calls, problem, expected) in [
        (vec![Run], "unloaded", Outcome::Refused),
        (vec![Load, Load], "double", Outcome::Refused),
        (vec![Load], "digest", Outcome::Refused),
        (vec![Load, Run], "zero", Outcome::Refused),
        (vec![Load, Run], "name", Outcome::Refused),
        (vec![Report], "gap", Outcome::Refused),
        (vec![Report], "attempt", Outcome::Refused),
        (vec![], "cut", Outcome::Failed),
        (vec![Stop], "stop", Outcome::Stopped),
    ] {
        let r = run(&calls, problem);
        assert!(
            matches!(r.as_slice(),[Message::Final(f)] if f.outcome()==expected && !f.reason().is_empty()),
            "{problem} {r:?}"
        );
    }
}

#[test]
fn load_requires_regular_file_and_assigned_length() {
    for problem in [
        "length",
        "directory",
        #[cfg(unix)]
        "symlink",
    ] {
        let replies = run(&[CallKind::Load], problem);
        assert!(
            matches!(replies.as_slice(), [Message::Final(f)] if f.outcome()==Outcome::Refused && f.reason()=="InvalidArtifact"),
            "{problem} {replies:?}"
        );
    }
}

#[test]
fn sealed_aggregates_answer_or_name_the_operation() {
    use CallKind::*;
    let replies = run(&[Load, Run], "tuple");
    assert!(
        matches!(replies.as_slice(), [Message::Capture(a), Message::Capture(_), Message::Final(_)]
            if a.refusal.is_none() && a.outputs[0].words() == 0.5f64.to_le_bytes()),
        "{replies:?}"
    );
    let replies = run(&[Load], "scan");
    assert!(
        matches!(replies.as_slice(), [Message::Final(f)] if f.reason() == "Unsupported(scan)"),
        "{replies:?}"
    );
}

/// The deepest nesting that the registry seals fits in the stack of the worker,
/// also in a debug build, whatever the system gives the first thread.
#[test]
fn the_worker_runs_64_nested_regions() {
    use CallKind::*;
    let replies = run(&[Load, Run], "nested");
    assert!(
        matches!(replies.as_slice(), [Message::Capture(a), Message::Capture(_), Message::Final(_)]
            if a.refusal.is_none() && a.outputs[0].words() == 0.75f64.to_le_bytes()),
        "{replies:?}"
    );
    let replies = run(&[Load], "deeper");
    assert!(
        matches!(replies.as_slice(), [Message::Final(f)]
            if f.outcome() == Outcome::Refused && f.reason().contains("more than 64 levels deep")),
        "{replies:?}"
    );
}

#[test]
fn only_the_last_run_is_reported_once_even_after_unload() {
    use CallKind::*;
    let messages = run(
        &[Report, Load, Run, Run, Unload, Report, Report],
        "nonfinite",
    );
    let [
        Message::Heartbeat(before),
        Message::Capture(_),
        Message::Capture(_),
        Message::Capture(a),
        Message::Capture(b),
        Message::Heartbeat(after),
        Message::Heartbeat(again),
        Message::Final(last),
    ] = messages.as_slice()
    else {
        panic!("{messages:?}")
    };
    assert_eq!(last.outcome(), Outcome::Complete);
    assert!(before.report.is_none() && again.report.is_none());
    for beat in [before, after, again] {
        assert!(
            matches!(&beat.used[..], [charge] if charge.meter() == Meter::WallNanoseconds && charge.amount.is_some())
        );
    }
    let r = after.report.as_ref().unwrap();
    assert_eq!(
        (a.case(), b.case(), r.case, r.repeats),
        (1, 1, Some(1), Some(2))
    );
    assert_eq!((a.nonfinite(), b.nonfinite()), (2, 2));
    assert_eq!(r.nonfinite, Some(a.nonfinite() + b.nonfinite()));
    let (median, p95) = (r.median_half_ns.unwrap(), r.p95_ns.unwrap());
    // For two repeats the median in half nanoseconds is the sum of their times.
    assert!(p95 <= median && median <= r.wall_ns.unwrap());
    assert!(r.wall_ns() <= after.used[0].amount());
    assert_eq!((r.peak_rss, r.peak_footprint), (None, None));
    assert_eq!(r.device(), "cpu");
    assert_eq!(
        r.backend_version(),
        concat!("mf-reference ", env!("CARGO_PKG_VERSION"))
    );
}

#[test]
fn a_single_repeat_and_a_refused_load() {
    use CallKind::*;
    let messages = run(&[Load, Run, Report], "single");
    let [
        Message::Capture(c),
        Message::Heartbeat(h),
        Message::Final(f),
    ] = messages.as_slice()
    else {
        panic!("{messages:?}")
    };
    assert_eq!(f.outcome(), Outcome::Complete);
    let r = h.report.as_ref().unwrap();
    assert_eq!(
        (r.case, r.repeats, r.nonfinite),
        (Some(0), Some(1), Some(0))
    );
    assert_eq!(r.case, c.case);
    assert_eq!(r.median_half_ns, Some(2 * r.p95_ns.unwrap()));
    assert_eq!(r.wall_ns, r.p95_ns);

    // A refused load terminates the stream even with an unreported run.
    let messages = run(&[Load, Run, Load], "reload");
    assert!(
        matches!(messages.as_slice(), [Message::Capture(_), Message::Capture(_), Message::Final(f)]
        if f.outcome() == Outcome::Refused && f.reason() == "AlreadyLoaded"),
        "{messages:?}"
    );
}

#[test]
fn worker_enforces_assignment_budget() {
    for which in ["memory", "time", "sufficient"] {
        let result = run(&[CallKind::Load, CallKind::Run], which);
        let [Message::Capture(a), Message::Capture(b), Message::Final(_)] = result.as_slice()
        else {
            panic!("{result:?}")
        };
        for capture in [a, b] {
            if which == "sufficient" {
                assert_eq!(capture.outputs[0].words(), 0.25f64.to_le_bytes().repeat(2));
            } else {
                assert_eq!(capture.refusal.as_deref(), Some("ReferenceTooLarge"));
                assert!(capture.outputs.is_empty());
            }
        }
    }
}
