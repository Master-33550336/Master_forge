//! JOIN: opening import handler. Exercise the actual admission paths.
use super::*;
use mf_platform::supervisor::{Origin, PlacementRequest, Tier, place};

#[test]
fn foreign_code_is_refused_before_requesting_inputs() {
    for tier in [Tier::Process, Tier::Sandbox, Tier::Vm] {
        let request = PlacementRequest {
            tier,
            origin: Origin::Foreign,
            needs: vec![],
        };
        let expected = place(request.clone()).unwrap_err();
        assert_eq!(expected.reason, "Foreign code is unavailable");
        let result = run_import(request, 12, || {
            panic!("A refused import must never build a job or stage the artifact")
        });
        assert!(matches!(result, Err(ImportError::Placement(e))
            if e.reason == expected.reason && e.missing == expected.missing));
    }
}

fn hex(text: &str) -> Vec<u8> {
    text.as_bytes()
        .chunks_exact(2)
        .map(|b| u8::from_str_radix(std::str::from_utf8(b).unwrap(), 16).unwrap())
        .collect()
}

#[test]
fn packed_weights_bind_the_tensor_name_and_both_digests() {
    // Signed int4 storage example, with a final half byte of filling.
    let record = hex(concat!(
        "126d662d7061636b65642d6c61796f75742f310177070101010800010701050110020b000001",
        "4b9faf2cb7265b49b09b5a2b3faaa0fa379c1c8897c201e3e85c641ecae7e331",
        "021d6a21d2fce6290bc5217a2b79c0a6b81cf8a7fbc8c238a682076b452666c1",
    ));
    let stored = hex("783f00");
    assert!(check_packed("w", &record, &stored).is_ok());
    assert!(check_packed("other", &record, &stored).is_err());
    assert!(check_packed("w", &record[1..], &stored).is_err());
    assert!(check_packed("w", &record, &stored[1..]).is_err());
    assert!(check_packed("w", &record, &hex("783f01")).is_err());
    // A name is counted in UTF-8 bytes. Exercise both lengths of the prefix.
    let port = "λ".repeat(64);
    let mut wide = record.clone();
    wide.splice(19..21, [0x80, 0x01].into_iter().chain(port.bytes()));
    assert!(check_packed(&port, &wide, &stored).is_ok());
    assert!(check_packed(&port[..126], &wide, &stored).is_err());
    let mut wrong = record;
    *wrong.last_mut().unwrap() ^= 1;
    assert!(check_packed("w", &wrong, &stored).is_err());
}

#[test]
fn packed_codes_refuse_invalid_words_filling_and_ranges_with_matching_storage_digest() {
    // Three trits in two bytes. These vectors pass the stored digest check.
    for (stored, record, reason) in [
        (
            "0902",
            concat!(
                "126d662d7061636b65642d6c61796f75742f3101770b01000000010201030103020b000000",
                "d2fc6cbe652a556899bfd97e676b4d12aa54c1a756440948d06f90ad32f39f1c",
                "fec174e369e7966ed871b46089f482ae6fc8f8004891cd3b3ae731868e3336e2",
            ),
            "word",
        ),
        (
            "0005",
            concat!(
                "126d662d7061636b65642d6c61796f75742f3101770b01000000010201030103020b000000",
                "693ff555e7a8722a3d8df635b599fe9915b2711fd1c6b3af02c17e405c03773f",
                "fec174e369e7966ed871b46089f482ae6fc8f8004891cd3b3ae731868e3336e2",
            ),
            "filling",
        ),
        (
            "0002",
            concat!(
                "126d662d7061636b65642d6c61796f75742f3101770b01000000010101030103020b000000",
                "0013f4c84c09ed4f906f561e31fb6cb5336107f6813206a1f8860ab1ad35f2b8",
                "fec174e369e7966ed871b46089f482ae6fc8f8004891cd3b3ae731868e3336e2",
            ),
            "range",
        ),
    ] {
        assert_eq!(
            check_packed("w", &hex(record), &hex(stored)),
            Err(mf_platform::store::record::Error::Layout(reason))
        );
    }
}
