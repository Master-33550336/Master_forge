use super::{Codebook, Int4, RustPackage};

fn clean(pkg: &RustPackage) {
    for (_, source) in pkg.files() {
        for forbidden in ["unsafe", "mf_", "mf-", "MasterForge", "master_forge"] {
            assert!(!source.contains(forbidden));
        }
    }
}

#[test]
fn grouped_signed_codes_and_row_tails() {
    let weights = Int4 {
        rows: 2,
        cols: 3,
        group: 2,
        packed: &[0x78, 0x0f, 0xf1, 0x00],
        zeros: &[0, -1, 0, 0],
        scales: &[0.25, 0.125, 1., 2.],
    };
    let direct = weights.emit(100_000).unwrap();
    assert_eq!(direct, weights.emit(100_000).unwrap());
    clean(&direct.package);
    println!("{}", direct.package.source);
    let p = weights.specialize(100_000).unwrap();
    assert_eq!(p, weights.specialize(100_000).unwrap());
    clean(&p.package);
    let s = &p.package.source;
    assert!(s.contains("bits32(0xc1000000)")); // low nibble -8
    assert!(s.contains("bits32(0x40e00000)"));
    assert_eq!(s.matches("W::mul32").count(), 6 + 4);
    assert_eq!(s.matches("support::write").count(), 2);
    assert!(weights.emit(100).is_err());
    for bad in [
        Int4 {
            group: 0,
            ..weights
        },
        Int4 {
            cols: usize::MAX,
            ..weights
        },
        Int4 {
            packed: &[0x78, 0xff, 0xf1, 0],
            ..weights
        },
        Int4 {
            zeros: &[0, -9, 0, 0],
            ..weights
        },
        Int4 {
            scales: &[1., 0., 1., 2.],
            ..weights
        },
        Int4 {
            scales: &[f32::MAX, 1., 1., 1.],
            ..weights
        },
        Int4 {
            scales: &[1., 1., 1., f32::NAN],
            ..weights
        },
    ] {
        assert!(bad.emit(100_000).is_err());
        assert!(bad.specialize(100_000).is_err());
    }
}

#[test]
fn partial_sums_per_codeword_and_no_padded_read() {
    let weights = Codebook {
        rows: 1,
        cols: 5,
        width: 2,
        entries: 2,
        tables: &[&[0.5, 0.25, 1., 8.], &[0.125, 0.25, 1., 8.]],
        indices: &[0, 0, 0, 0, 1, 1],
        scales: Some(&[0.5]),
    };
    let direct = weights.emit(100_000).unwrap();
    assert_eq!(direct, weights.emit(100_000).unwrap());
    clean(&direct.package);
    println!("{}", direct.package.source);
    let p = weights.specialize(100_000).unwrap();
    assert_eq!(p, weights.specialize(100_000).unwrap());
    clean(&p.package);
    let s = &p.package.source;
    assert_eq!(s.matches("W::mul32").count(), 6 + 1);
    assert!(!s.contains("0x41000000")); // last codeword's second word
    assert!(s.find("W::add32").unwrap() < s.find("W::mul32").unwrap());
    assert!(
        Codebook {
            scales: None,
            ..weights
        }
        .emit(100_000)
        .is_ok()
    );
    for bad in [
        Codebook {
            width: 0,
            ..weights
        },
        Codebook {
            entries: usize::MAX,
            ..weights
        },
        Codebook {
            tables: &[],
            ..weights
        },
        Codebook {
            indices: &[0, 0, 0, 0, 1, 2],
            ..weights
        },
        Codebook {
            tables: &[&[f32::MAX; 4], &[f32::MAX; 4]],
            ..weights
        },
        Codebook {
            tables: &[&[f32::NAN; 4], &[1.; 4]],
            ..weights
        },
        Codebook {
            scales: Some(&[f32::INFINITY]),
            ..weights
        },
    ] {
        assert!(bad.emit(100_000).is_err());
        assert!(bad.specialize(100_000).is_err());
    }
}

#[test]
fn r2_packed_input_is_decoded_by_the_kernel() {
    let w = Int4 {
        rows: 1,
        cols: 2,
        group: 2,
        packed: &[0x78],
        zeros: &[0],
        scales: &[1.],
    };
    let p = w.emit(100_000).unwrap().package;
    let s = &p.source;
    assert!(s.contains("v1: &[i64]") && s.contains("support::read(v1,"));
    assert!(
        s.contains("support::quot(") && s.contains("support::rem(") && s.contains("W::exact32(")
    );
    assert_eq!(
        p,
        Int4 {
            packed: &[0x12],
            ..w
        }
        .emit(100_000)
        .unwrap()
        .package
    );
    clean(&p);
}

#[test]
fn r2_indices_are_read_in_the_kernel() {
    let w = Codebook {
        rows: 1,
        cols: 3,
        width: 1,
        entries: 2,
        tables: &[&[0.25, 0.5]],
        indices: &[0, 0, 1],
        scales: None,
    };
    let p = w.emit(100_000).unwrap().package;
    let s = &p.source;
    assert!(s.contains("v1: &[i64]") && s.contains("support::read(v1,"));
    assert!(s.contains("support::eq(") && s.contains("if v") && s.contains("support::read(v2,"));
    assert_eq!(
        p,
        Codebook {
            indices: &[1, 1, 0],
            ..w
        }
        .emit(100_000)
        .unwrap()
        .package
    );
    clean(&p);
}
