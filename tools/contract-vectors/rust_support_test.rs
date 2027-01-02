// Test only the pinned library. No generated program is built here.
#[path = "../../schemas/contracts/rust/support.rs"]
mod support;
use support::{Fault, Native, Words};

#[test]
fn exact_words_rounding_and_exceptions() {
    for bits in [0, 1, 0x80000000, 0x7fa00001, 0xffffffff] {
        assert_eq!(Native::bits32(bits).to_bits(), bits);
    }
    for bits in [0, 1, 1 << 63, 0x7ff0000000000001, u64::MAX] {
        assert_eq!(Native::bits64(bits).to_bits(), bits);
    }
    assert_eq!(Native::sub32(5.0, 3.0), 2.0);
    assert_eq!(Native::sub64(5.0, 3.0), 2.0);
    assert_eq!(Native::mul32(5.0, 3.0), 15.0);
    assert_eq!(Native::mul64(5.0, 3.0), 15.0);
    assert_eq!(Native::div32(5.0, 0.0), f32::INFINITY);
    assert_eq!(Native::div64(5.0, 0.0), f64::INFINITY);
    assert_eq!(Native::add32(1.0, f32::EPSILON / 2.0), 1.0);
    assert_eq!(Native::add64(1.0, f64::EPSILON / 2.0), 1.0);
    assert_eq!(Native::mul32(f32::MAX, 2.0), f32::INFINITY);
    assert_eq!(Native::mul64(f64::MAX, 2.0), f64::INFINITY);
    assert_eq!(Native::div32(-0.0, 2.0).to_bits(), 1 << 31);
    assert_eq!(Native::div64(-0.0, 2.0).to_bits(), 1 << 63);
    assert_eq!(
        Native::sub32(f32::INFINITY, f32::INFINITY).to_bits(),
        0x7fc00000
    );
    assert_eq!(
        Native::sub64(f64::INFINITY, f64::INFINITY).to_bits(),
        0x7ff8000000000000
    );
    assert_eq!(
        Native::narrow(Native::widen(f32::from_bits(1))).to_bits(),
        1
    );
    assert_eq!(Native::exact32(i32::MAX), Err(Fault::NotExact));
    assert_eq!(Native::exact32(i32::MIN), Ok(-2147483648.0));
}

#[test]
fn ordered_integer_checks() {
    use support::*;
    assert_eq!(bits_i32(u32::MAX), -1);
    assert_eq!(bits_i64(u64::MAX), -1);
    assert_eq!(add_i32(5, 3), Ok(8));
    assert_eq!(sub_i32(5, 3), Ok(2));
    assert_eq!(mul_i32(5, 3), Ok(15));
    assert_eq!(add(5, 3), Ok(8));
    assert_eq!(sub(5, 3), Ok(2));
    assert_eq!(mul(5, 3), Ok(15));
    assert_eq!(add_i32(i32::MAX, 1), Err(Fault::IntegerOverflow));
    assert_eq!(sub_i32(i32::MIN, 1), Err(Fault::IntegerOverflow));
    assert_eq!(mul_i32(i32::MIN, -1), Err(Fault::IntegerOverflow));
    assert_eq!(add(i64::MAX, 1), Err(Fault::IntegerOverflow));
    assert_eq!(sub(i64::MIN, 1), Err(Fault::IntegerOverflow));
    assert_eq!(mul(i64::MAX, 2), Err(Fault::IntegerOverflow));
    assert_eq!(quot(-7, 3), Ok(-3));
    assert_eq!(rem(-7, 3), Ok(2));
    for bad in [0, -1] {
        assert_eq!(quot(i64::MIN, bad), Err(Fault::DivisorNotPositive));
        assert_eq!(rem(i64::MIN, bad), Err(Fault::DivisorNotPositive));
    }
    assert_eq!(scalar_i32(i64::MAX), Err(Fault::IntegerOverflow));
    assert_eq!(scalar_u32(-1), Err(Fault::IntegerOverflow));
    assert_eq!(scalar_u64(-1), Err(Fault::IntegerOverflow));
    assert!(lt(-1, 0) && eq(1, 1));
}

#[test]
fn reached_guard_and_draft_bounds() {
    use support::*;
    assert_eq!(need(true, Fault::EmptyAxis), Ok(()));
    for fault in [
        Fault::ShapeMismatch,
        Fault::AxisMissing,
        Fault::ElementCount,
        Fault::NotPermutation,
        Fault::SettingInvalid,
        Fault::EmptyAxis,
        Fault::IntegerOverflow,
        Fault::NotExact,
        Fault::IndexOutside,
        Fault::DivisorNotPositive,
        Fault::SwitchIndexOutside,
        Fault::LoopBoundExceeded,
    ] {
        assert_eq!(need(false, fault), Err(fault));
    }
    let mut data = [2, 3];
    assert_eq!(len(&data), Ok(2));
    for i in [-1, 2, i64::MAX] {
        assert_eq!(read(&data, i), Err(Fault::IndexOutside));
        assert_eq!(write(&mut data, i, 8), Err(Fault::IndexOutside));
        assert_eq!(data, [2, 3]);
    }
    assert_eq!(read::<u32>(&[], 0), Err(Fault::IndexOutside));
    assert_eq!(write(&mut data, 0, 4), Ok(()));
    assert_eq!(read(&data, 0), Ok(4));
}
