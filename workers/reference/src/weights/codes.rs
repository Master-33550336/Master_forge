//! Integer operands in row order. These are views over the submitted bytes,
//! never a second expanded copy. For one continuous stream open a single row
//! and reshape it without changing the packing stride.
//!
//! JOIN: the store admits the layout record, including logical range and both
//! digests. A view only checks the physical operands of the unpack operation.
use super::product;
use crate::{
    Element::{self, *},
    Error::*,
    ReferenceBudget, Result,
};

#[derive(Clone, Copy)]
enum Packing {
    Plain {
        width: usize,
    },
    Digits {
        width: usize,
        base: u64,
        count: usize,
        high: bool,
    },
    Bits {
        width: usize,
    },
}

#[derive(Clone, Copy)]
pub struct Codes<'a> {
    bytes: &'a [u8],
    pub(super) shape: [usize; 2],
    run: usize,
    stride: usize,
    signed: bool,
    packing: Packing,
}

fn word(bytes: &[u8]) -> u64 {
    let mut le = [0; 8];
    le[..bytes.len()].copy_from_slice(bytes);
    u64::from_le_bytes(le)
}

impl<'a> Codes<'a> {
    fn open(
        bytes: &'a [u8],
        shape: [usize; 2],
        stride: usize,
        signed: bool,
        packing: Packing,
    ) -> Result<Self> {
        if product(shape[0], stride)? != bytes.len() {
            return Err(ShapeMismatch);
        }
        product(shape[0], shape[1])?;
        Ok(Self {
            bytes,
            shape,
            run: shape[1],
            stride,
            signed,
            packing,
        })
    }

    pub fn reshape(mut self, shape: [usize; 2]) -> Result<Self> {
        if product(shape[0], shape[1])? != self.shape[0] * self.shape[1] {
            return Err(ShapeMismatch);
        }
        self.shape = shape;
        Ok(self)
    }

    pub fn plain(
        bytes: &'a [u8],
        element: Element,
        shape: [usize; 2],
        budget: &ReferenceBudget,
    ) -> Result<Self> {
        budget.check()?;
        let signed = match element {
            I8 | I16 | I32 | I64 => true,
            U8 | U16 | U32 | U64 => false,
            _ => return Err(ShapeMismatch),
        };
        let width = element.width();
        Self::open(
            bytes,
            shape,
            product(shape[1], width)?,
            signed,
            Packing::Plain { width },
        )
    }

    /// Radix and number of digits in one word, with the declared order and sign.
    pub fn digits(
        bytes: &'a [u8],
        element: Element,
        shape: [usize; 2],
        (base, count): (u64, usize),
        high: bool,
        signed: bool,
        budget: &ReferenceBudget,
    ) -> Result<Self> {
        budget.check()?;
        let width = element.width();
        if !matches!(element, U8 | U16 | U32 | U64)
            || !(2..=i64::MAX as u64).contains(&base)
            || !(1..=64).contains(&count)
            || (signed && (!base.is_power_of_two() || base > 1 << 32))
        {
            return Err(SettingInvalid);
        }
        let limit = u128::from(base)
            .checked_pow(count as u32)
            .filter(|&n| n <= 1u128 << (8 * width))
            .ok_or(SettingInvalid)?;
        let stride = product(shape[1].div_ceil(count), width)?;
        let view = Self::open(
            bytes,
            shape,
            stride,
            signed,
            Packing::Digits {
                width,
                base,
                count,
                high,
            },
        )?;
        let tail = shape[1] % count;
        if stride != 0 {
            for row in bytes.chunks_exact(stride) {
                for (i, chunk) in row.chunks_exact(width).enumerate() {
                    budget.poll(i)?;
                    if u128::from(word(chunk)) >= limit {
                        return Err(InvalidArtifact);
                    }
                }
                if tail != 0 {
                    let last = word(&row[stride - width..]);
                    let has_padding = if high {
                        !last.is_multiple_of(base.pow((count - tail) as u32))
                    } else {
                        last >= base.pow(tail as u32)
                    };
                    if has_padding {
                        return Err(InvalidArtifact);
                    }
                }
            }
        }
        budget.check()?;
        Ok(view)
    }

    pub fn bits(
        bytes: &'a [u8],
        shape: [usize; 2],
        width: usize,
        signed: bool,
        budget: &ReferenceBudget,
    ) -> Result<Self> {
        budget.check()?;
        if !(1..=32).contains(&width) {
            return Err(SettingInvalid);
        }
        let bits = product(shape[1], width)?;
        let stride = bits.div_ceil(8);
        let view = Self::open(bytes, shape, stride, signed, Packing::Bits { width })?;
        if !bits.is_multiple_of(8) {
            for (i, row) in bytes.chunks_exact(stride).enumerate() {
                budget.poll(i)?;
                if row[stride - 1] >> (bits % 8) != 0 {
                    return Err(InvalidArtifact);
                }
            }
        }
        budget.check()?;
        Ok(view)
    }

    pub fn get(&self, i: usize) -> Option<i128> {
        if i >= self.shape[0] * self.shape[1] {
            return None;
        }
        let start = (i / self.run) * self.stride;
        let row = &self.bytes[start..start + self.stride];
        let j = i % self.run;
        let (raw, modulus) = match self.packing {
            Packing::Plain { width } => {
                (word(&row[j * width..(j + 1) * width]), 1i128 << (8 * width))
            }
            Packing::Digits {
                width,
                base,
                count,
                high,
            } => {
                let pos = if high {
                    count - 1 - j % count
                } else {
                    j % count
                };
                let offset = j / count * width;
                (
                    word(&row[offset..offset + width]) / base.pow(pos as u32) % base,
                    i128::from(base),
                )
            }
            Packing::Bits { width } => {
                let bit = j * width;
                let part = word(&row[bit / 8..(bit + width).div_ceil(8)]);
                ((part >> (bit % 8)) & ((1 << width) - 1), 1i128 << width)
            }
        };
        let raw = i128::from(raw);
        Some(if self.signed && raw >= modulus / 2 {
            raw - modulus
        } else {
            raw
        })
    }
}
