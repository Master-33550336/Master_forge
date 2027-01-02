use super::Session;
use mf_types::RequestId;

const PAIRS: &str = include_str!("../pairs.toml");
fn id(i: usize) -> RequestId {
    RequestId::from_raw(i as u128 + 1)
}
fn frames(field: &str) -> Vec<[u8; 64]> {
    PAIRS
        .lines()
        .filter_map(|l| l.strip_prefix(field))
        .map(|s| {
            let hex = s.trim_matches('"');
            assert_eq!(hex.len(), 128);
            std::array::from_fn(|i| u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).unwrap())
        })
        .collect()
}
fn begin() -> Session {
    let inputs = frames("input = ");
    Session::new(std::array::from_fn(|i| {
        (id(i), inputs[i][..32].try_into().unwrap())
    }))
    .unwrap()
}
fn exchanges() -> Session {
    let mut session = begin();
    let requests = frames("input = ");
    let expected = frames("reply = ");
    assert_eq!((requests.len(), expected.len()), (3, 3));
    for (i, frame) in requests.iter().enumerate() {
        let reply = session.echo(id(i), "echo", frame, |r| r == id(i)).unwrap();
        assert_eq!(reply, expected[i]);
        session.accept(id(i), &reply, |r| r == id(i)).unwrap();
    }
    session
}
#[test]
fn local_transcript() {
    assert!(PAIRS.contains("allowed = [\"echo\"]"));
    let mut session = exchanges();
    session.close(true).unwrap();
    for frame in frames("reply = ") {
        println!("echo {:02x?} matched", frame);
    }
    println!("clean close");
    assert!(session.close(true).is_err());
}

#[test]
fn all_rejections() {
    let inputs = frames("input = ");
    let original = inputs[0];
    let mut seen = Vec::new();
    let mut reject = |reason: &'static str, s: &mut Session| {
        assert!(s.echo(id(0), "echo", &original, |_| true).is_err());
        assert!(s.close(true).is_err());
        seen.push(reason);
        println!("refused {reason}");
    };
    for (reason, op, mut bytes, ok) in [
        ("unknown operation", "shell", original.to_vec(), true),
        ("wrong frame length", "echo", original[..63].to_vec(), true),
        ("trailing bytes", "echo", vec![0; 65], true),
        ("wrong seed or order", "echo", original.to_vec(), true),
        ("changed challenge", "echo", original.to_vec(), true),
        ("nonzero padding", "echo", original.to_vec(), true),
        ("stale or absent grant", "echo", original.to_vec(), false),
    ] {
        match reason {
            "trailing bytes" => bytes[..64].copy_from_slice(&original),
            "wrong seed or order" => bytes[32] = inputs[1][32],
            "changed challenge" => bytes[0] ^= 1,
            "nonzero padding" => bytes[63] = 1,
            _ => (),
        }
        let mut s = begin();
        assert!(s.echo(id(0), op, &bytes, |_| ok).is_err());
        reject(reason, &mut s);
    }
    for reason in [
        "repeated request",
        "changed reply",
        "missing reply",
        "wrong request binding",
    ] {
        let mut s = begin();
        let mut reply = s.echo(id(0), "echo", &original, |_| true).unwrap();
        match reason {
            "repeated request" => assert!(s.echo(id(0), "echo", &original, |_| true).is_err()),
            "changed reply" => {
                reply[63] ^= 1;
                assert!(s.accept(id(0), &reply, |_| true).is_err());
            }
            "missing reply" => assert!(s.close(true).is_err()),
            _ => assert!(s.accept(id(1), &reply, |_| true).is_err()),
        }
        reject(reason, &mut s);
    }
    let mut s = exchanges();
    assert!(s.echo(id(3), "echo", &original, |_| true).is_err());
    reject("extra request", &mut s);
    let mut s = exchanges();
    assert!(s.close(false).is_err());
    reject("unclean close", &mut s);
    let mut expected: Vec<_> = PAIRS
        .split_once("reject = [")
        .unwrap()
        .1
        .split_once(']')
        .unwrap()
        .0
        .split('"')
        .skip(1)
        .step_by(2)
        .collect();
    expected.sort();
    seen.sort();
    assert_eq!(seen, expected);
}

#[test]
fn no_retry_or_stale_acceptance() {
    let r = frames("input = ");
    let mut s = begin();
    let reply = s.echo(id(0), "echo", &r[0], |_| true).unwrap();
    assert!(s.accept(id(0), &reply, |_| false).is_err());
    assert!(s.accept(id(0), &reply, |_| true).is_err());
    let mut s = begin();
    let reply = s.echo(id(0), "echo", &r[0], |_| true).unwrap();
    s.accept(id(0), &reply, |_| true).unwrap();
    assert!(s.echo(id(0), "echo", &r[0], |_| true).is_err());
    assert!(Session::new([(id(0), [0; 32]); 3]).is_err());
}
