use super::*;

const BAD: Error = Error::Layout("record");
const SIZE: Error = Error::Layout("size");
const DIGEST: Error = Error::Layout("digest");

fn width(tag: u64) -> Result<usize> {
    match tag {
        0 | 4 | 8 => Ok(8),
        1 | 5 | 9 => Ok(4),
        2 | 3 | 6 | 10 => Ok(2),
        7 | 11..=14 => Ok(1),
        _ => Err(BAD),
    }
}
fn range(tag: u64) -> Result<(i128, i128)> {
    let n = width(tag)? * 8;
    match tag {
        4..=7 => Ok((-(1 << (n - 1)), (1 << (n - 1)) - 1)),
        8..=11 => Ok((0, (1 << n) - 1)),
        12 => Ok((0, 1)),
        _ => Err(BAD),
    }
}
fn word(bytes: &[u8]) -> u64 {
    let mut b = [0; 8];
    b[..bytes.len()].copy_from_slice(bytes);
    u64::from_le_bytes(b)
}
fn whole(r: &mut Cursor<'_>) -> Result<i128> {
    let sign = r.byte()?;
    let bytes = r.blob()?;
    if bytes.len() > 8 || bytes.last() == Some(&0) || sign > 1 || (bytes.is_empty() && sign == 1) {
        return Err(BAD);
    }
    let v = i128::from(word(bytes));
    Ok(if sign == 1 { -v } else { v })
}

enum Packing {
    Plain(u64),
    Digits {
        base: u128,
        count: usize,
        bytes: usize,
        high: bool,
        limit: u128,
    },
    Bits(usize),
}
struct Layout<'a> {
    logical: u64,
    bounds: Option<(i128, i128)>,
    shape: Vec<u64>,
    packing: Packing,
    row: bool,
    sign: bool,
    stored: &'a [u8],
    digest: &'a [u8],
}
fn parse(bytes: &[u8]) -> Result<Layout<'_>> {
    let mut r = Cursor(bytes);
    if r.blob()? != b"mf-packed-layout/1" {
        return Err(BAD);
    }
    let port = r.blob()?;
    if port.len() > 1024 || std::str::from_utf8(port).is_err() {
        return Err(BAD);
    }
    let logical = r.n()?;
    width(logical)?;
    let bounds = if r.flag()? {
        let (a, b) = (whole(&mut r)?, whole(&mut r)?);
        let (low, high) = range(logical)?;
        if a > b || a < low || b > high {
            return Err(BAD);
        }
        Some((a, b))
    } else {
        None
    };
    if bounds.is_some() != (4..=12).contains(&logical) {
        return Err(BAD);
    }
    let shape = r.many(256, Cursor::n)?;
    let packing = match r.n()? {
        0 => {
            let t = r.n()?;
            if let Some((a, b)) = bounds {
                let (min, max) = range(t)?;
                if min > a || max < b {
                    return Err(BAD);
                }
            } else if t != logical {
                return Err(BAD);
            }
            Packing::Plain(t)
        }
        1 if bounds.is_some() => {
            let base = u128::from(r.n()?);
            let count = r.count(64)?;
            let t = r.n()?;
            if !(8..=11).contains(&t) || base < 2 || count == 0 {
                return Err(BAD);
            }
            let bytes = width(t)?;
            let limit = base.checked_pow(count as u32).ok_or(BAD)?;
            if limit > 1u128 << (bytes * 8) {
                return Err(BAD);
            }
            Packing::Digits {
                base,
                count,
                bytes,
                high: r.flag()?,
                limit,
            }
        }
        2 if bounds.is_some() => {
            let w = r.count(32)?;
            if w == 0 {
                return Err(BAD);
            }
            Packing::Bits(w)
        }
        _ => return Err(BAD),
    };
    let row = r.flag()?;
    let sign = r.flag()?;
    if sign
        && !match packing {
            Packing::Plain(_) => false,
            Packing::Digits { base, .. } => base.is_power_of_two() && base <= 1 << 32,
            Packing::Bits(_) => true,
        }
    {
        return Err(BAD);
    }
    let stored = r.take(32)?;
    let digest = r.take(32)?;
    r.end()?;
    Ok(Layout {
        logical,
        bounds,
        shape,
        packing,
        row,
        sign,
        stored,
        digest,
    })
}

/// Check packed_layout@1 in load order without allocating an unpacked tensor.
pub fn check_layout(record: &[u8], stored: &[u8]) -> Result<()> {
    let l = parse(record).map_err(|_| BAD)?;
    let total = if l.shape.contains(&0) {
        0
    } else {
        l.shape
            .iter()
            .try_fold(1usize, |a, &n| a.checked_mul(usize::try_from(n).ok()?))
            .ok_or(SIZE)?
    };
    let len = if l.row && total != 0 {
        l.shape.last().copied().unwrap_or(1) as usize
    } else {
        total
    };
    let size = match l.packing {
        Packing::Plain(t) => len.checked_mul(width(t)?),
        Packing::Digits { count, bytes, .. } => len.div_ceil(count).checked_mul(bytes),
        Packing::Bits(w) => len.checked_mul(w).map(|n| n.div_ceil(8)),
    }
    .ok_or(SIZE)?;
    if size.checked_mul(total.checked_div(len).unwrap_or(0)) != Some(stored.len()) {
        return Err(SIZE);
    }
    if blake3::hash(stored).as_bytes() != l.stored {
        return Err(DIGEST);
    }
    if let Packing::Digits { bytes, limit, .. } = l.packing
        && stored
            .chunks_exact(bytes)
            .any(|b| u128::from(word(b)) >= limit)
    {
        return Err(Error::Layout("word"));
    }
    let mut logical = blake3::Hasher::new();
    let mut outside = false;
    let output = width(l.logical)?;
    for data in stored.chunks(size.max(1)) {
        if l.bounds.is_none() {
            logical.update(data);
            continue;
        }
        let slots = match l.packing {
            Packing::Plain(_) => len,
            Packing::Digits { bytes, count, .. } => (size / bytes) * count,
            Packing::Bits(w) => {
                let tail = len * w % 8;
                if tail != 0 && data[size - 1] >> tail != 0 {
                    return Err(Error::Layout("filling"));
                }
                len
            }
        };
        for i in 0..slots {
            let (d, radix, signed) = match l.packing {
                Packing::Plain(t) => {
                    let n = width(t)?;
                    (
                        i128::from(word(&data[i * n..][..n])),
                        1i128 << (8 * n),
                        (4..=7).contains(&t),
                    )
                }
                Packing::Digits {
                    base,
                    count,
                    bytes,
                    high,
                    ..
                } => {
                    let p = if high {
                        count - 1 - i % count
                    } else {
                        i % count
                    };
                    let v = u128::from(word(&data[i / count * bytes..][..bytes]));
                    (
                        (v / base.pow(p as u32) % base) as i128,
                        base as i128,
                        l.sign,
                    )
                }
                Packing::Bits(w) => {
                    let mut d = 0;
                    for bit in 0..w {
                        let j = i * w + bit;
                        d |= i128::from((data[j / 8] >> (j % 8)) & 1) << bit;
                    }
                    (d, 1i128 << w, l.sign)
                }
            };
            if i >= len {
                if d != 0 {
                    return Err(Error::Layout("filling"));
                }
                continue;
            }
            let v = if signed && d >= radix / 2 {
                d - radix
            } else {
                d
            };
            outside |= l.bounds.is_some_and(|(a, b)| v < a || v > b);
            logical.update(&v.to_le_bytes()[..output]);
        }
    }
    if outside {
        return Err(Error::Layout("range"));
    }
    if logical.finalize().as_bytes() != l.digest {
        return Err(DIGEST);
    }
    Ok(())
}
