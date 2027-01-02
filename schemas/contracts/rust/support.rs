//! Fixed scalar operations for rust-template@1. No ambient state or I/O.

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Fault {
    ShapeMismatch,
    AxisMissing,
    ElementCount,
    NotPermutation,
    SettingInvalid,
    EmptyAxis,
    IntegerOverflow,
    NotExact,
    IndexOutside,
    DivisorNotPositive,
    SwitchIndexOutside,
    LoopBoundExceeded,
}

pub trait Words {
    type F32: Copy;
    type F64: Copy;

    fn bits32(bits: u32) -> Self::F32;
    fn bits64(bits: u64) -> Self::F64;
    fn add32(a: Self::F32, b: Self::F32) -> Self::F32;
    fn sub32(a: Self::F32, b: Self::F32) -> Self::F32;
    fn mul32(a: Self::F32, b: Self::F32) -> Self::F32;
    fn div32(a: Self::F32, b: Self::F32) -> Self::F32;
    fn add64(a: Self::F64, b: Self::F64) -> Self::F64;
    fn sub64(a: Self::F64, b: Self::F64) -> Self::F64;
    fn mul64(a: Self::F64, b: Self::F64) -> Self::F64;
    fn div64(a: Self::F64, b: Self::F64) -> Self::F64;
    fn widen(a: Self::F32) -> Self::F64;
    fn narrow(a: Self::F64) -> Self::F32;
    fn exact32(a: i32) -> Result<Self::F32, Fault>;
}

pub struct Native;

fn rounded32(x: f32) -> f32 {
    if x.is_nan() {
        f32::from_bits(0x7fc00000)
    } else {
        x
    }
}

fn rounded64(x: f64) -> f64 {
    if x.is_nan() {
        f64::from_bits(0x7ff8000000000000)
    } else {
        x
    }
}

impl Words for Native {
    type F32 = f32;
    type F64 = f64;

    fn bits32(bits: u32) -> f32 {
        f32::from_bits(bits)
    }

    fn bits64(bits: u64) -> f64 {
        f64::from_bits(bits)
    }

    fn add32(a: f32, b: f32) -> f32 {
        rounded32(a + b)
    }

    fn sub32(a: f32, b: f32) -> f32 {
        rounded32(a - b)
    }

    fn mul32(a: f32, b: f32) -> f32 {
        rounded32(a * b)
    }

    fn div32(a: f32, b: f32) -> f32 {
        rounded32(a / b)
    }

    fn add64(a: f64, b: f64) -> f64 {
        rounded64(a + b)
    }

    fn sub64(a: f64, b: f64) -> f64 {
        rounded64(a - b)
    }

    fn mul64(a: f64, b: f64) -> f64 {
        rounded64(a * b)
    }

    fn div64(a: f64, b: f64) -> f64 {
        rounded64(a / b)
    }

    fn widen(a: f32) -> f64 {
        rounded64(f64::from(a))
    }

    fn narrow(a: f64) -> f32 {
        rounded32(a as f32)
    }

    fn exact32(a: i32) -> Result<f32, Fault> {
        let value = a as f32;
        // Both conversions to binary64 are exact, including at i32::MAX.
        if f64::from(value) == f64::from(a) {
            Ok(value)
        } else {
            Err(Fault::NotExact)
        }
    }
}

pub fn bits_i32(bits: u32) -> i32 {
    i32::from_ne_bytes(bits.to_ne_bytes())
}

pub fn bits_i64(bits: u64) -> i64 {
    i64::from_ne_bytes(bits.to_ne_bytes())
}

pub fn add_i32(a: i32, b: i32) -> Result<i32, Fault> {
    a.checked_add(b).ok_or(Fault::IntegerOverflow)
}

pub fn sub_i32(a: i32, b: i32) -> Result<i32, Fault> {
    a.checked_sub(b).ok_or(Fault::IntegerOverflow)
}

pub fn mul_i32(a: i32, b: i32) -> Result<i32, Fault> {
    a.checked_mul(b).ok_or(Fault::IntegerOverflow)
}

pub fn add(a: i64, b: i64) -> Result<i64, Fault> {
    a.checked_add(b).ok_or(Fault::IntegerOverflow)
}

pub fn sub(a: i64, b: i64) -> Result<i64, Fault> {
    a.checked_sub(b).ok_or(Fault::IntegerOverflow)
}

pub fn mul(a: i64, b: i64) -> Result<i64, Fault> {
    a.checked_mul(b).ok_or(Fault::IntegerOverflow)
}

pub fn quot(a: i64, b: i64) -> Result<i64, Fault> {
    if b <= 0 {
        return Err(Fault::DivisorNotPositive);
    }
    Ok(a.div_euclid(b))
}

pub fn rem(a: i64, b: i64) -> Result<i64, Fault> {
    if b <= 0 {
        return Err(Fault::DivisorNotPositive);
    }
    Ok(a.rem_euclid(b))
}

pub fn scalar_i32(a: i64) -> Result<i32, Fault> {
    i32::try_from(a).map_err(|_| Fault::IntegerOverflow)
}

pub fn scalar_u32(a: i64) -> Result<u32, Fault> {
    u32::try_from(a).map_err(|_| Fault::IntegerOverflow)
}

pub fn scalar_u64(a: i64) -> Result<u64, Fault> {
    u64::try_from(a).map_err(|_| Fault::IntegerOverflow)
}

pub fn lt(a: i64, b: i64) -> bool {
    a < b
}

pub fn eq(a: i64, b: i64) -> bool {
    a == b
}

pub fn need(condition: bool, fault: Fault) -> Result<(), Fault> {
    if condition { Ok(()) } else { Err(fault) }
}

pub fn len<E>(data: &[E]) -> Result<i64, Fault> {
    i64::try_from(data.len()).map_err(|_| Fault::IntegerOverflow)
}

pub fn read<E: Copy>(data: &[E], index: i64) -> Result<E, Fault> {
    let at = usize::try_from(index).map_err(|_| Fault::IndexOutside)?;
    data.get(at).copied().ok_or(Fault::IndexOutside)
}

pub fn write<E>(data: &mut [E], index: i64, value: E) -> Result<(), Fault> {
    let at = usize::try_from(index).map_err(|_| Fault::IndexOutside)?;
    *data.get_mut(at).ok_or(Fault::IndexOutside)? = value;
    Ok(())
}
