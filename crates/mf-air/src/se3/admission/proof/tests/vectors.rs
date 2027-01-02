//! Labeled local checks. An isolated pass does not register a definition.
use super::*;
use boundary::{sum, unit};
use std::collections::BTreeMap;

pub(in crate::se3::admission::proof) mod cases;
mod rows;

// The generator emits compact arrays and single-line fields, with no
// escapes in this family. Ignore commas inside nested arrays and strings.
fn parts(s: &str) -> Vec<&str> {
    let mut depth = 0;
    let mut quoted = false;
    s.split(|c| {
        match c {
            '"' => quoted = !quoted,
            '[' | '{' if !quoted => depth += 1,
            ']' | '}' if !quoted => depth -= 1,
            ',' if !quoted && depth == 0 => return true,
            _ => (),
        }
        false
    })
    .filter(|s| !s.is_empty())
    .map(|s| s.trim_matches('"'))
    .collect()
}
pub(in crate::se3::admission::proof) fn array(s: &str) -> Vec<&str> {
    if s.is_empty() {
        return vec![];
    }
    parts(s.strip_prefix('[').unwrap().strip_suffix(']').unwrap())
}
pub(in crate::se3::admission::proof) type Case = BTreeMap<&'static str, &'static str>;
pub(in crate::se3::admission::proof) type Cases = BTreeMap<&'static str, Case>;
pub(in crate::se3::admission::proof) fn get(c: &Case, key: &str) -> &'static str {
    c.get(key).copied().unwrap_or("")
}
fn fields(line: &'static str) -> Case {
    let fields = parts(&line[1..line.len() - 1]);
    fields
        .into_iter()
        .map(|f| {
            let (k, v) = f.split_once("\":").unwrap();
            (k, v.trim_matches('"'))
        })
        .collect()
}
fn arg_text(s: &str) -> String {
    if !s.starts_with('[') {
        return s.into();
    }
    let a = array(s);
    match a.as_slice() {
        [t] => t.to_string(),
        ["list", t, v] if v.starts_with('[') => format!(
            "list({},[{}])",
            arg_text(t),
            array(v)
                .into_iter()
                .map(arg_text)
                .collect::<Vec<_>>()
                .join(",")
        ),
        [op, args @ ..] => format!(
            "{op}({})",
            args.iter()
                .copied()
                .map(arg_text)
                .collect::<Vec<_>>()
                .join(",")
        ),
        _ => panic!("{s}"),
    }
}
fn encoded(s: &str) -> Vec<u8> {
    registry::test_expression(&arg_text(s))
}
pub(in crate::se3::admission::proof) fn expr(s: &str) -> Expr {
    if s.starts_with('[') {
        decode::expr(&encoded(s))
    } else {
        Int(s.parse().unwrap())
    }
}
pub(in crate::se3::admission::proof) fn answer<T>(r: Result<T>) -> String {
    match r {
        Ok(_) => "accept".into(),
        Err(e) => format!("{}/{}", e.name, e.reason),
    }
}
pub(in crate::se3::admission::proof) fn stopped<T>(r: Step<T>) -> String {
    match r {
        Ok(_) | Err(Stop::Excluded) => "accept".into(),
        Err(Stop::Check(_, e)) => answer::<()>(Err(e.into())),
        Err(Stop::Exhausted(_)) => answer::<()>(Err(exhausted())),
    }
}
fn evaluate(c: &Case, all: &Cases) -> String {
    match c["test"] {
        "membership" | "range emptiness" | "constraint truth" => domain::vector(c),
        "cache" if c["id"] == "cache-earlier" => rows::run(c, all),
        "cache" | "local meter" | "local continuation" => cache::vector(c, all),
        "comparison"
        | "signature domain"
        | "arity"
        | "count expression"
        | "ordered expressions"
        | "ordered lets"
        | "let"
        | "repeat"
        | "emit"
        | "gives"
        | "reduction"
        | "view"
        | "rule"
        | "scalar"
        | "count proof"
        | "official meter"
        | "isolated meter" => cases::run(c, all),
        "definition" | "row" | "signature" | "precedence" | "region" | "syntax and slots" => {
            rows::run(c, all)
        }
        other => panic!("unknown check {other}"),
    }
}
#[test]
fn local_proof_scenarios() {
    let mut all = Cases::new();
    for line in include_str!("../../../../../../../schemas/air-se3/vectors/scenarios.jsonl")
        .lines()
        .filter(|s| s.contains("\"family\":\"proof\""))
    {
        assert!(!line.contains('\\'));
        let c = fields(line);
        assert!(all.insert(c["id"], c).is_none());
    }
    assert_eq!(all.len(), 545);
    let mut failures = vec![];
    for (id, c) in &all {
        match std::panic::catch_unwind(|| evaluate(c, &all)) {
            Ok(a) if a == c["expected"] => (),
            other => failures.push(format!("{id}: got {other:?}, expected {}", c["expected"])),
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn proof_steps_is_an_inclusive_limit() {
    let mut n = 0;
    for line in include_str!("../../../../../../../schemas/air-se3/vectors/limits.jsonl")
        .lines()
        .filter(|s| s.contains("\"limit\":\"proof_steps\""))
    {
        let c = fields(line);
        let mut meter = Meter {
            cap: wire::limit_named("proof_steps"),
            used: c["value"].parse::<u64>().unwrap() - 1,
        };
        assert_eq!(meter.charge().is_ok(), c["within_limit"] == "true");
        n += 1;
    }
    assert_eq!(n, 3);
}
mod regressions;
