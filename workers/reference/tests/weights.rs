use mf_reference::{Element::*, Error, Number, ReferenceBudget, Tensor, Type, weights::*};
use std::time::{Duration, Instant};

fn budget(bytes: usize) -> ReferenceBudget {
    ReferenceBudget {
        memory_bytes: bytes,
        deadline: Instant::now() + Duration::from_secs(60),
    }
}
fn floats(element: mf_reference::Element, shape: &[usize], data: &[f64]) -> Tensor {
    Tensor {
        ty: Type::Array(element, shape.to_vec()),
        data: data.iter().copied().map(Number::Float).collect(),
    }
}

#[test]
fn signed_nibbles_and_nonbinary_digits() {
    let b = budget(1024);
    for word in 0..=255u8 {
        let bytes = [word];
        for signed in [false, true] {
            let codes = Codes::digits(&bytes, U8, [1, 2], (16, 2), false, signed, &b).unwrap();
            for i in 0..2 {
                let d = i128::from((word >> (i * 4)) & 15);
                assert_eq!(
                    codes.get(i),
                    Some(if signed && d >= 8 { d - 16 } else { d })
                );
            }
            assert_eq!(codes.get(2), None);
        }
        let ternary = Codes::digits(&bytes, U8, [1, 5], (3, 5), false, false, &b);
        if word >= 243 {
            assert!(ternary.is_err())
        } else {
            let codes = ternary.unwrap();
            let mut x = word;
            for i in 0..5 {
                assert_eq!(codes.get(i), Some(i128::from(x % 3)));
                x /= 3;
            }
        }
    }
    let high = Codes::digits(&[0x90], U8, [1, 1], (16, 2), true, true, &b).unwrap();
    assert_eq!(high.get(0), Some(-7));
    assert!(Codes::digits(&[0x91], U8, [1, 1], (16, 2), true, true, &b).is_err());
    assert!(Codes::digits(&[0], U8, [1, 1], (3, 5), false, true, &b).is_err());
    assert!(Codes::digits(&[0], U8, [1, 1], (3, 6), false, false, &b).is_err());
    assert!(Codes::digits(&[], U8, [1, 1], (3, 5), false, false, &b).is_err());
}

#[test]
fn bits_cross_bytes_and_restart_each_row() {
    let b = budget(1024);
    let bytes = [0xff, 0x03, 0x08, 0x01, 0x04, 0x00];
    let codes = Codes::bits(&bytes, [2, 2], 10, true, &b).unwrap();
    assert_eq!(
        (0..4).map(|i| codes.get(i).unwrap()).collect::<Vec<_>>(),
        [-1, -512, 1, 1]
    );
    let mut bad = bytes;
    bad[5] = 0x10;
    assert!(Codes::bits(&bad, [2, 2], 10, true, &b).is_err());
    for w in [0, 33] {
        assert!(Codes::bits(&[], [0, 0], w, false, &b).is_err());
    }
    let wide = Codes::bits(&[0, 0, 0, 128], [1, 1], 32, true, &b).unwrap();
    assert_eq!(wide.get(0), Some(i128::from(i32::MIN)));
}

#[test]
fn groups_restart_and_preserve_short_tail() {
    let b = budget(4096);
    let q = Codes::digits(
        &[0x21, 0x0f, 0x43, 0x05],
        U8,
        [2, 3],
        (16, 2),
        false,
        true,
        &b,
    )
    .unwrap();
    let z = Codes::digits(&[0x10, 0x32], U8, [2, 2], (16, 2), false, true, &b).unwrap();
    let s = floats(F32, &[2, 2], &[0.5, 0.25, 1., 2.]);
    let mut words = vec![];
    let w = Weights::Groups {
        q,
        z,
        scales: &s,
        group: 2,
    };
    w.walk(1, &b, |_, block| {
        words.extend_from_slice(block);
        Ok(())
    })
    .unwrap();
    assert_eq!(words, [0.5, 1., -0.5, 1., 2., 4.]);
    assert_eq!(
        w.walk(2, &budget(47), |_, _| panic!()),
        Err(Error::ReferenceTooLarge)
    );
    let expired = ReferenceBudget {
        memory_bytes: 1024,
        deadline: Instant::now(),
    };
    assert_eq!(
        w.walk(1, &expired, |_, _| panic!()),
        Err(Error::ReferenceTooLarge)
    );
    for bad in [0., -1., f64::INFINITY, f64::NAN] {
        let scales = floats(F32, &[2, 2], &[0.5, 0.25, 1., bad]);
        assert!(
            Weights::Groups {
                q,
                z,
                scales: &scales,
                group: 2
            }
            .walk(1, &b, |_, _| panic!())
            .is_err()
        );
    }
}

#[test]
fn codebooks_round_each_add_in_order_and_skip_the_tail() {
    let b = budget(4096);
    let tables = floats(F32, &[3, 1, 1, 2], &[16777216., 2., 1., 3., -16777216., 4.]);
    let scales = floats(F32, &[9], &[2.; 9]);
    let indices = Codes::plain(&[0; 54], U8, [9, 6], &b).unwrap();
    let w = Weights::Codebook {
        tables: &tables,
        indices,
        scales: Some(&scales),
        cols: 3,
        output: F32,
    };
    for rows in [1, 7, 9] {
        let mut words = vec![];
        w.walk(rows, &b, |offset, block| {
            assert_eq!(offset * 3, words.len());
            words.extend_from_slice(block);
            Ok(())
        })
        .unwrap();
        assert_eq!(
            words.iter().map(|x| x.to_bits()).collect::<Vec<_>>(),
            [0f64.to_bits(), 18f64.to_bits(), 0f64.to_bits()].repeat(9)
        );
    }
    let bad = Codes::plain(&[1; 54], U8, [9, 6], &b).unwrap();
    let invalid = Weights::Codebook {
        tables: &tables,
        indices: bad,
        scales: None,
        cols: 3,
        output: F64,
    };
    assert_eq!(
        invalid.walk(1, &b, |_, _| panic!()),
        Err(Error::IndexOutside)
    );
}

#[test]
fn full_matrix_exceeds_both_old_limits() {
    let b = budget(4096 * 8);
    let bytes = vec![0x11; 4096 * 2048];
    let q = Codes::digits(&bytes, U8, [4096, 4096], (16, 2), false, false, &b).unwrap();
    let z = Codes::plain(&[0; 4096], U8, [4096, 1], &b).unwrap();
    let s = floats(F32, &[4096, 1], &[0.5; 4096]);
    let mut seen = 0;
    Weights::Groups {
        q,
        z,
        scales: &s,
        group: 4096,
    }
    .walk(1, &b, |i, row| {
        assert_eq!(i, seen);
        assert_eq!(row.len(), 4096);
        assert!(row.iter().all(|&x| x == 0.5));
        seen += 1;
        Ok(())
    })
    .unwrap();
    assert_eq!(seen, 4096);
}

#[test]
fn groups_round_only_after_exact_conversion() {
    let b = budget(4096);
    let q = Codes::plain(&[0xff; 8], U64, [1, 1], &b).unwrap();
    let z = Codes::plain(&[0; 8], U64, [1, 1], &b).unwrap();
    let s = floats(F64, &[1, 1], &[1.]);
    assert_eq!(
        Weights::Groups {
            q,
            z,
            scales: &s,
            group: 1
        }
        .walk(1, &b, |_, _| panic!()),
        Err(Error::NotExact)
    );
    let signed = Codes::plain(&[128], I8, [1, 1], &b).unwrap();
    let zero = Codes::plain(&[127], I8, [1, 1], &b).unwrap();
    let w = Weights::Groups {
        q: signed,
        z: zero,
        scales: &s,
        group: 7,
    };
    w.walk(1, &b, |_, v| {
        assert_eq!(v, [-255.]);
        Ok(())
    })
    .unwrap();
    assert!(w.walk(0, &b, |_, _| panic!()).is_err());
    let huge = floats(F32, &[1, 1], &[f32::MAX as f64]);
    assert!(
        Weights::Groups {
            q: signed,
            z: zero,
            scales: &huge,
            group: 1
        }
        .walk(1, &b, |_, _| panic!())
        .is_err()
    );
}

#[test]
fn empty_matrix_and_single_bit_run() {
    let b = budget(1024);
    let empty = Codes::bits(&[], [4, 0], 1, false, &b).unwrap();
    let s = floats(F32, &[4, 0], &[]);
    Weights::Groups {
        q: empty,
        z: empty,
        scales: &s,
        group: 1,
    }
    .walk(1, &b, |_, _| panic!())
    .unwrap();
    let continuous = Codes::bits(&[0x29], [1, 6], 1, false, &b)
        .unwrap()
        .reshape([2, 3])
        .unwrap();
    let z = Codes::plain(&[0, 0], U8, [2, 1], &b).unwrap();
    let scales = floats(F32, &[2, 1], &[1., 2.]);
    let mut words = vec![];
    Weights::Groups {
        q: continuous,
        z,
        scales: &scales,
        group: 3,
    }
    .walk(1, &b, |_, row| {
        words.extend_from_slice(row);
        Ok(())
    })
    .unwrap();
    assert_eq!(words, [1., 0., 0., 2., 0., 2.]);
}

#[test]
fn unsigned_full_width_radix() {
    let b = budget(1024);
    for base in [1u64 << 63, u64::MAX] {
        for value in [7, base - 1] {
            let bytes = value.to_le_bytes();
            let codes = Codes::digits(&bytes, U64, [1, 1], (base, 1), false, false, &b).unwrap();
            assert_eq!(codes.get(0), Some(i128::from(value)));
        }
        let bytes = base.to_le_bytes();
        assert!(matches!(
            Codes::digits(&bytes, U64, [1, 1], (base, 1), false, false, &b),
            Err(Error::InvalidArtifact)
        ));
        assert!(matches!(
            Codes::digits(&bytes, U64, [1, 1], (base, 1), false, true, &b),
            Err(Error::SettingInvalid)
        ));
    }
}

#[test]
fn low_first_nonzero_padding_is_refused() {
    let b = budget(1024);
    let codes = Codes::digits(
        &[0x21, 0x03, 0x54, 0x06],
        U8,
        [2, 3],
        (16, 2),
        false,
        false,
        &b,
    )
    .unwrap();
    assert_eq!(codes.get(3), Some(4));
    assert!(matches!(
        Codes::digits(
            &[0x21, 0x13, 0x54, 0x06],
            U8,
            [2, 3],
            (16, 2),
            false,
            false,
            &b
        ),
        Err(Error::InvalidArtifact)
    ));
}

#[test]
fn finite_codebook_row_scales_include_zero_and_negative() {
    let b = budget(1024);
    let tables = floats(F32, &[1, 1, 1, 1], &[3.]);
    let indices = Codes::plain(&[0, 0], U8, [2, 1], &b).unwrap();
    for (values, expected) in [([0., -1.], [0., -3.]), ([0., 0.], [0., 0.])] {
        let scales = floats(F32, &[2], &values);
        let w = Weights::Codebook {
            tables: &tables,
            indices,
            scales: Some(&scales),
            cols: 1,
            output: F32,
        };
        let mut result = vec![];
        w.walk(1, &b, |_, block| {
            result.extend_from_slice(block);
            Ok(())
        })
        .unwrap();
        assert_eq!(result, expected);
    }
}

#[test]
fn unreferenced_nonfinite_table_word_is_refused() {
    let b = budget(1024);
    let indices = Codes::plain(&[0], U8, [1, 1], &b).unwrap();
    for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        let tables = floats(F32, &[1, 1, 2, 1], &[3., bad]);
        let w = Weights::Codebook {
            tables: &tables,
            indices,
            scales: None,
            cols: 1,
            output: F32,
        };
        assert_eq!(w.walk(1, &b, |_, _| panic!()), Err(Error::InvalidArtifact));
    }
}

#[test]
fn nonfinite_row_scale_is_refused_even_without_columns() {
    let b = budget(1024);
    let tables = floats(F32, &[1, 1, 1, 1], &[3.]);
    for cols in [0, 1] {
        let indices = Codes::plain(&[0, 0][..2 * cols], U8, [2, cols], &b).unwrap();
        for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            let scales = floats(F32, &[2], &[1., bad]);
            let w = Weights::Codebook {
                tables: &tables,
                indices,
                scales: Some(&scales),
                cols,
                output: F32,
            };
            assert_eq!(w.walk(1, &b, |_, _| panic!()), Err(Error::InvalidArtifact));
        }
    }
}
