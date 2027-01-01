//! Read tab-separated conformance checks from standard input. Each line
//! identifies the case, entry point, type, expected answer and input bytes.
mod nested;
use mf_air::se3::{self, Codec, Pin, Value};
use std::io::{self, BufRead};

fn bytes(text: &str) -> Vec<u8> {
    let text = text.strip_prefix("0x").unwrap_or(text);
    assert!(text.len().is_multiple_of(2));
    text.as_bytes()
        .chunks_exact(2)
        .map(|p| {
            let digit = |x: u8| (x as char).to_digit(16).unwrap() as u8;
            (digit(p[0]) << 4) | digit(p[1])
        })
        .collect()
}

fn hex(d: &[u8; 32]) -> String {
    format!("0x{}", blake3::Hash::from_bytes(*d))
}

fn check(fields: &[&str]) -> Result<String, se3::Error> {
    let (mode, kind, data) = (fields[1], fields[2], bytes(fields[4]));
    let accepted = |ok| {
        if ok {
            "accept".to_string()
        } else {
            "different bytes".to_string()
        }
    };
    let pin = Pin::new(se3::PROFILE, Some(*se3::schema()), Codec::Se3)?;
    Ok(match mode {
        "nested" => {
            let k = fields[0].parse().unwrap();
            let order = std::env::args().nth(1).unwrap().parse().unwrap();
            let rights = se3::Approvals::default();
            let encoded = nested::program(k, order, 17).encode(&[pin], &rights)?;
            let g = se3::read_program(&encoded, &[pin])?;
            assert_eq!(hex(g.root()), kind, "graph {k}");
            assert!(encoded == data, "graph {k}: exchange differs");
            assert_eq!(g.encode(), encoded);
            if order == 0 {
                for edit in 0..12 {
                    let changed = nested::program(k, 0, edit).encode(&[pin], &rights)?;
                    assert_ne!(
                        g.root(),
                        se3::inspect(&changed)?.root(),
                        "graph {k} edit {edit}"
                    );
                }
            }
            hex(&g.view()?)
        }
        "floor" => {
            use mf_air::DType::*;
            let dtype = |text: &str| {
                [F64, F32, BF16, F16, F8E4M3, F8E5M2]
                    .into_iter()
                    .find(|d| format!("{d:?}").eq_ignore_ascii_case(text))
                    .unwrap()
            };
            let held = dtype(kind).with_floor(dtype(fields[5])).unwrap();
            format!("{held:?}").to_lowercase()
        }
        "value" => accepted(Value::read(kind, &data)?.encode() == data),
        "swap" => {
            let before = bytes(fields[5]);
            assert_ne!(before, data);
            if let Ok(value) = Value::read(kind, &data) {
                assert_eq!(value.encode(), data);
            }
            "different bytes".to_string()
        }
        "registered" => accepted(se3::meaning(kind).is_some_and(|m| m.bytes() == data)),
        "hash" => hex(&blake3::derive_key(
            &format!("w1 air-se/3 {}", kind.replace('_', " ")),
            &data,
        )),
        "plain" => hex(blake3::hash(&data).as_bytes()),
        "inspect" => accepted(se3::inspect(&data)?.encode() == data),
        "root" => hex(se3::inspect(&data)?.root()),
        "graph" => {
            let g = se3::inspect(&data)?;
            assert_eq!(hex(g.root()), kind);
            assert_eq!(g.encode(), data);
            hex(&g.view()?)
        }
        "roll" => {
            let mut rights = se3::Approvals::default();
            rights
                .promises
                .insert(*se3::meaning("core.tensor/roll@1").unwrap().digest());
            accepted(se3::read_with_approvals(&data, &[pin], &rights)?.encode() == data)
        }
        "padded" => {
            let mut input = vec![0; fields[5].parse().unwrap()];
            input[..data.len()].copy_from_slice(&data);
            accepted(se3::inspect(&input)?.encode() == input)
        }
        "submission" => {
            let mut program = nested::program(64, 0, 17);
            let root = program.regions.last_mut().unwrap();
            root.rows[0].operation = kind.into();
            program.encode(&[pin], &se3::Approvals::default())?;
            accepted(true)
        }
        "program" => accepted(se3::read_program(&data, &[pin])?.encode() == data),
        _ => panic!("unknown test entry point {mode}"),
    })
}
fn main() {
    let mut total = 0;
    let mut mismatches = 0;
    for line in io::stdin().lock().lines() {
        let line = line.unwrap();
        let parts: Vec<_> = line.split('\t').collect();
        let actual = check(&parts).unwrap_or_else(|e| format!("{}/{}", e.name, e.reason));
        if actual != parts[3] {
            println!(
                "{}\t{}\t{}\t{}\t{}",
                parts[0], parts[1], parts[2], parts[3], actual
            );
            mismatches += 1;
        }
        total += 1;
    }
    eprintln!("{total} checks, {mismatches} mismatches");
    assert!(total > 0 && mismatches == 0);
}
