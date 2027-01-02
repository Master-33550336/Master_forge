//! Decode admitted, stored weight operands in row order. The consumer borrows
//! one block at a time. It must discard its work if the walk fails.
mod codes;
use super::{Element, Error::*, Number, ReferenceBudget, Result, Tensor, arithmetic, numbers, ops};
pub use codes::Codes;

fn product(a: usize, b: usize) -> Result<usize> {
    a.checked_mul(b).ok_or(ReferenceTooLarge)
}

pub enum Weights<'a> {
    Groups {
        q: Codes<'a>,
        z: Codes<'a>,
        scales: &'a Tensor,
        group: usize,
    },
    /// Tables have shape [M,J,K,D]. Indices are [R,B,M] with the last
    /// two axes viewed as one row of B*M logical u32 values.
    Codebook {
        tables: &'a Tensor,
        indices: Codes<'a>,
        scales: Option<&'a Tensor>,
        cols: usize,
        output: Element,
    },
}

fn finite(v: Number) -> Result<f64> {
    match v {
        Number::Float(x) if x.is_finite() => Ok(x),
        _ => Err(InvalidArtifact),
    }
}

fn validate(t: &Tensor, positive: bool, budget: &ReferenceBudget) -> Result<()> {
    let (e, dims) = t.ty.array()?;
    if !numbers::floating(e) || ops::elements(dims).map_err(|_| ReferenceTooLarge)? != t.data.len()
    {
        return Err(ShapeMismatch);
    }
    for (i, &v) in t.data.iter().enumerate() {
        budget.poll(i)?;
        let x = finite(v)?;
        if (positive && x <= 0.) || v.convert(e)? != v {
            return Err(InvalidArtifact);
        }
    }
    Ok(())
}

impl Weights<'_> {
    pub fn walk(
        &self,
        rows: usize,
        budget: &ReferenceBudget,
        mut consume: impl FnMut(usize, &[f64]) -> Result<()>,
    ) -> Result<()> {
        budget.check()?;
        arithmetic()?;
        if rows == 0 {
            return Err(SettingInvalid);
        }
        match *self {
            Self::Groups {
                q,
                z,
                scales,
                group,
            } => {
                let [r, c] = q.shape;
                if group == 0 || group > i64::MAX as usize {
                    return Err(SettingInvalid);
                }
                let g = c.div_ceil(group);
                let (e, shape) = scales.ty.array()?;
                if z.shape != [r, g] || shape != z.shape {
                    return Err(ShapeMismatch);
                }
                validate(scales, true, budget)?;
                walk_matrix(
                    [r, c],
                    rows,
                    budget,
                    |i, j| {
                        let k = i * g + j / group;
                        let difference = q.get(i * c + j).ok_or(ShapeMismatch)?
                            - z.get(k).ok_or(ShapeMismatch)?;
                        let exact = finite(Number::Int(difference).convert(e)?)?;
                        finite(Number::Float(exact * finite(scales.data[k])?).convert(e)?)
                    },
                    &mut consume,
                )
            }
            Self::Codebook {
                tables,
                indices,
                scales,
                cols,
                output,
            } => {
                let (element, shape) = tables.ty.array()?;
                let &[m, j, k, d] = shape else {
                    return Err(ShapeMismatch);
                };
                if m == 0
                    || d == 0
                    || !matches!(element, Element::F32 | Element::F16 | Element::Bf16)
                    || !matches!(output, Element::F32 | Element::F64)
                {
                    return Err(ShapeMismatch);
                }
                let blocks = cols.div_ceil(d);
                let [r, width] = indices.shape;
                if (j != 1 && j != blocks) || width != product(blocks, m)? {
                    return Err(ShapeMismatch);
                }
                validate(tables, false, budget)?;
                if let Some(s) = scales {
                    if s.ty.array()? != (element, &[r][..]) {
                        return Err(ShapeMismatch);
                    }
                    validate(s, false, budget)?;
                }
                walk_matrix(
                    [r, cols],
                    rows,
                    budget,
                    |row, col| {
                        let block = col / d;
                        let table = if j == 1 { 0 } else { block };
                        let entry = |t| {
                            let index = indices
                                .get(row * width + block * m + t)
                                .ok_or(ShapeMismatch)?;
                            let index = u32::try_from(index).map_err(|_| IndexOutside)? as usize;
                            if index >= k {
                                return Err(IndexOutside);
                            }
                            finite(tables.data[((t * j + table) * k + index) * d + col % d])
                        };
                        let mut x = entry(0)?;
                        for t in 1..m {
                            budget.poll(t)?;
                            x = finite(Number::Float(x + entry(t)?).convert(output)?)?;
                        }
                        if let Some(s) = scales {
                            x = finite(Number::Float(x * finite(s.data[row])?).convert(output)?)?;
                        }
                        Ok(x)
                    },
                    &mut consume,
                )
            }
        }
    }
}

fn walk_matrix(
    [height, width]: [usize; 2],
    rows: usize,
    budget: &ReferenceBudget,
    decode: impl Fn(usize, usize) -> Result<f64>,
    consume: &mut impl FnMut(usize, &[f64]) -> Result<()>,
) -> Result<()> {
    let len = product(rows.min(height), width)?;
    budget.check()?;
    if len == 0 {
        return Ok(());
    }
    if product(len, size_of::<f64>())? > budget.memory_bytes {
        return Err(ReferenceTooLarge);
    }
    let mut data = Vec::new();
    data.try_reserve_exact(len).map_err(|_| ReferenceTooLarge)?;
    // Validate even the last decoded word before handing out the first block.
    // The second pass rereads immutable operands and needs no matrix-sized cache.
    for check_only in [true, false] {
        for first in (0..height).step_by(rows) {
            data.clear();
            for i in first..first.saturating_add(rows).min(height) {
                for j in 0..width {
                    budget.poll(j)?;
                    let x = decode(i, j)?;
                    if !check_only {
                        data.push(x);
                    }
                }
            }
            budget.check()?;
            if !check_only {
                consume(first, &data)?;
                budget.check()?;
            }
        }
    }
    Ok(())
}
