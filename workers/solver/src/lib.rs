#![forbid(unsafe_code)]
//! Solver worker.

use std::io::{self, BufRead, BufReader, Read, Write};

/// Exchange one pinned input from the trusted emitter with the supervised
/// program. The caller must close and reap the process on every return.
pub fn exchange(
    input: &str,
    mut stdin: impl Write,
    stdout: impl Read,
    reply_bytes: usize,
) -> io::Result<Vec<u8>> {
    let (body, requests) = input
        .split_once("(check-sat)\n")
        .ok_or_else(|| io::Error::other("No solver question. Restage the trusted input."))?;
    let limit = reply_bytes.min(mf_wire::MAX_BYTES);
    let mut reader = BufReader::new(stdout.take(limit as u64 + 1));
    let mut bytes = Vec::new();
    writeln!(stdin, "{body}(check-sat)")?;
    stdin.flush()?;
    reader.read_until(b'\n', &mut bytes)?;
    let request = match bytes.as_slice() {
        b"sat\n" => requests.lines().find(|s| s.starts_with("(get-value ")),
        b"unsat\n" => requests.lines().find(|s| *s == "(get-unsat-core)"),
        b"unknown\n" => Some(
            requests
                .lines()
                .find(|s| *s == "(get-info :reason-unknown)")
                .ok_or_else(|| {
                    io::Error::other("No request for the reason. Restage the trusted input.")
                })?,
        ),
        _ => {
            return Err(io::Error::other(
                "Incomplete solver answer. Discard this run.",
            ));
        }
    };
    if let Some(next) = request {
        writeln!(stdin, "{next}")?;
    }
    writeln!(stdin, "(exit)")?;
    stdin.flush()?;
    drop(stdin);
    let start = bytes.len();
    reader.read_to_end(&mut bytes)?;
    if bytes.len() > limit {
        return Err(io::Error::other(
            "Solver reply too large. Check the output budget.",
        ));
    }
    if request.is_some() && bytes[start..].iter().all(u8::is_ascii_whitespace) {
        return Err(io::Error::other(
            "Incomplete solver reply. Discard this run.",
        ));
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    const QUERY: &str =
        "(check-sat)\n(get-value (d0))\n(get-unsat-core)\n(get-info :reason-unknown)\n";

    #[test]
    fn send_only_the_continuation_for_the_answer() {
        for (answer, continuation) in [
            (
                "unknown\n(:reason-unknown timeout)\n",
                "(get-info :reason-unknown)",
            ),
            (
                "unknown\n(:reason-unknown \"timeout\")\n",
                "(get-info :reason-unknown)",
            ),
            ("sat\n((d0 1))\n", "(get-value (d0))"),
            ("unsat\n(s0)\n", "(get-unsat-core)"),
        ] {
            let mut sent = Vec::new();
            let raw = exchange(QUERY, &mut sent, answer.as_bytes(), answer.len()).unwrap();
            assert_eq!(raw, answer.as_bytes());
            assert_eq!(
                sent,
                format!("(check-sat)\n{continuation}\n(exit)\n").as_bytes()
            );
            assert!(exchange(QUERY, Vec::new(), answer.as_bytes(), answer.len() - 1).is_err());
        }
    }

    #[test]
    fn stop_on_a_short_or_unexpected_reply_or_a_missing_request() {
        for answer in ["", "sat", "error\n", "unknown\n", "unknown\n  \n"] {
            assert!(exchange(QUERY, Vec::new(), answer.as_bytes(), 100).is_err());
        }
        assert!(exchange("(check-sat)\n", Vec::new(), b"unknown\n".as_slice(), 100).is_err());
        assert!(exchange("", Vec::new(), b"sat\n".as_slice(), 100).is_err());
        assert_eq!(
            exchange("(check-sat)\n", Vec::new(), b"sat\n".as_slice(), 4).unwrap(),
            b"sat\n"
        );
    }
}
