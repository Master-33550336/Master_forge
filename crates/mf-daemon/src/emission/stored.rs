//! Specialize a contiguous binary32 matrix-vector product to immutable
//! stored codes. No decoded weight matrix or dynamic index is needed.
//! These candidates change rounding and are never automatic substitutions.
use super::{
    RustPackage, ScanError,
    scalar::{Built, Writer},
};
use std::collections::BTreeMap;

/// Requires a separate equivalence proof, policy tolerance, matching
/// validation and independent readback before use.
#[derive(Debug, PartialEq, Eq)]
pub struct Reordered {
    pub package: RustPackage,
}

/// Signed int4, low digit first, restarting at a byte per row. Zero
/// points are signed int4 values expanded to i8, one per row and group.
#[derive(Clone, Copy)]
pub struct Int4<'a> {
    pub rows: usize,
    pub cols: usize,
    pub group: usize,
    pub packed: &'a [u8],
    pub zeros: &'a [i8],
    pub scales: &'a [f32],
}

/// Shared row-major tables [entries,width]. The final block may be
/// short. Indices are plain u32 in row, block, table order.
#[derive(Clone, Copy)]
pub struct Codebook<'a> {
    pub rows: usize,
    pub cols: usize,
    pub width: usize,
    pub entries: usize,
    pub tables: &'a [&'a [f32]],
    pub indices: &'a [u32],
    pub scales: Option<&'a [f32]>,
}

fn require(ok: bool, what: &str) -> Built<()> {
    if ok {
        Ok(())
    } else {
        Err(ScanError::Unsupported(what.into()))
    }
}

fn product(a: usize, b: usize) -> Built<usize> {
    a.checked_mul(b).ok_or(ScanError::Size)
}

fn start(rows: usize, cols: usize, limit: usize) -> Built<Writer> {
    let mut w = Writer::new(&["&[W::F32]", "&mut [W::F32]"], limit)?;
    w.length(0, cols)?;
    w.length(1, rows)?;
    Ok(w)
}

fn scaled(w: &mut Writer, sum: usize, factor: f32) -> Built<usize> {
    let scale = w.word(factor.to_bits())?;
    w.binary("mul", sum, scale)
}

impl Int4<'_> {
    pub fn emit(&self, limit: usize) -> Built<Reordered> {
        let Self {
            rows,
            cols,
            group,
            packed,
            zeros,
            scales,
        } = *self;
        require(
            group > 0 && cols > 0,
            "Use a positive group width and column count.",
        )?;
        let stride = cols.div_ceil(2);
        let groups = cols.div_ceil(group);
        require(
            packed.len() == product(rows, stride)?
                && zeros.len() == product(rows, groups)?
                && scales.len() == zeros.len(),
            "Check the packed row lengths, scales and zero points.",
        )?;
        let mut w = start(rows, cols, limit)?;
        let zero = w.word(0)?;
        for (r, row) in packed.chunks_exact(stride).enumerate() {
            require(
                cols.is_multiple_of(2) || row[stride - 1] < 16,
                "Clear the unused high digit.",
            )?;
            let mut result = zero;
            for k in 0..groups {
                let z = zeros[r * groups + k];
                let s = scales[r * groups + k];
                require(
                    (-8..=7).contains(&z) && s.is_finite() && s > 0.,
                    "Check the signed zero point and positive finite group scale.",
                )?;
                let mut partial = zero;
                let first = k * group;
                for c in first..cols.min(first.saturating_add(group)) {
                    let digit = (row[c / 2] >> (4 * (c % 2))) & 15;
                    let q = i16::from(digit) - 16 * i16::from(digit >> 3);
                    let delta = f32::from(q - i16::from(z));
                    require(
                        (delta * s).is_finite(),
                        "A decoded group weight is not finite.",
                    )?;
                    let index = w.index(c)?;
                    let x = w.read(0, index)?;
                    let term = scaled(&mut w, x, delta)?;
                    partial = w.binary("add", partial, term)?;
                }
                let contribution = scaled(&mut w, partial, s)?;
                result = w.binary("add", result, contribution)?;
            }
            let at = w.index(r)?;
            w.write(1, at, result)?;
        }
        Ok(Reordered {
            package: w.finish()?,
        })
    }
}

impl Codebook<'_> {
    pub fn emit(&self, limit: usize) -> Built<Reordered> {
        let Self {
            rows,
            cols,
            width,
            entries,
            tables,
            indices,
            scales,
        } = *self;
        require(
            width > 0 && cols > 0 && entries > 0 && !tables.is_empty(),
            "Supply a nonempty codebook and positive dimensions.",
        )?;
        let stride = product(cols.div_ceil(width), tables.len())?;
        let size = product(entries, width)?;
        require(
            indices.len() == product(rows, stride)?
                && tables
                    .iter()
                    .all(|t| t.len() == size && t.iter().all(|x| x.is_finite())),
            "Check codebook dimensions, index count and finite table words.",
        )?;
        if let Some(a) = scales {
            require(
                a.len() == rows && a.iter().all(|x| x.is_finite()),
                "Supply one finite scale per row.",
            )?;
        }
        let mut w = start(rows, cols, limit)?;
        let zero = w.word(0)?;
        for (r, row) in indices.chunks_exact(stride).enumerate() {
            let mut sums = BTreeMap::new();
            for (j, block) in row.chunks_exact(tables.len()).enumerate() {
                require(
                    block.iter().all(|&code| (code as usize) < entries),
                    "An index is outside its table.",
                )?;
                for i in 0..width.min(cols - j * width) {
                    let at = w.index(j * width + i)?;
                    let x = w.read(0, at)?;
                    let mut decoded = 0.;
                    for (b, &code) in block.iter().enumerate() {
                        let slot = code as usize * width + i;
                        let word = tables[b][slot];
                        decoded = if b == 0 { word } else { decoded + word };
                        let sum = sums.entry((b, slot)).or_insert(zero);
                        *sum = w.binary("add", *sum, x)?;
                    }
                    if let Some(a) = scales {
                        decoded *= a[r];
                    }
                    require(
                        decoded.is_finite(),
                        "A decoded codebook weight is not finite.",
                    )?;
                }
            }
            let mut result = zero;
            for ((b, slot), partial) in sums {
                let term = scaled(&mut w, partial, tables[b][slot])?;
                result = w.binary("add", result, term)?;
            }
            if let Some(a) = scales {
                result = scaled(&mut w, result, a[r])?;
            }
            let at = w.index(r)?;
            w.write(1, at, result)?;
        }
        Ok(Reordered {
            package: w.finish()?,
        })
    }
}
