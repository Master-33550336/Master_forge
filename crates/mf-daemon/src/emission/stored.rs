//! Binary32 matrix-vector products for immutable stored weights. The
//! direct route reads the validated storage at entry. The constant route
//! separately specializes one exact set of weights. Both need readback.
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
    fn validate(&self) -> Built<(usize, usize)> {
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

        for (r, row) in packed.chunks_exact(stride).enumerate() {
            require(
                cols.is_multiple_of(2) || row[stride - 1] < 16,
                "Clear the unused high digit.",
            )?;

            for k in 0..groups {
                let z = zeros[r * groups + k];
                let s = scales[r * groups + k];
                require(
                    (-8..=7).contains(&z) && s.is_finite() && s > 0.,
                    "Check the signed zero point and positive finite group scale.",
                )?;

                let first = k * group;
                for c in first..cols.min(first.saturating_add(group)) {
                    let delta = decoded(row, c, z);
                    require(
                        (delta * s).is_finite(),
                        "A decoded group weight is not finite.",
                    )?;
                }
            }
        }
        Ok((stride, groups))
    }

    /// Constant specialization for one immutable binding.
    pub fn specialize(&self, limit: usize) -> Built<Reordered> {
        let (stride, groups) = self.validate()?;
        let mut w = start(self.rows, self.cols, limit)?;
        let zero = w.word(0)?;
        for (r, row) in self.packed.chunks_exact(stride).enumerate() {
            let mut result = zero;
            for k in 0..groups {
                let mut partial = zero;
                let first = k * self.group;
                let s = self.scales[r * groups + k];
                for c in first..self.cols.min(first.saturating_add(self.group)) {
                    let delta = decoded(row, c, self.zeros[r * groups + k]);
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
    fn validate(&self) -> Built<usize> {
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

        for (r, row) in indices.chunks_exact(stride).enumerate() {
            for (j, block) in row.chunks_exact(tables.len()).enumerate() {
                require(
                    block.iter().all(|&code| (code as usize) < entries),
                    "An index is outside its table.",
                )?;
                for i in 0..width.min(cols - j * width) {
                    let mut decoded = 0.;
                    for (b, &code) in block.iter().enumerate() {
                        let slot = code as usize * width + i;
                        let word = tables[b][slot];
                        decoded = if b == 0 { word } else { decoded + word };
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
        }
        Ok(stride)
    }

    /// Constant specialization for one immutable binding.
    pub fn specialize(&self, limit: usize) -> Built<Reordered> {
        let stride = self.validate()?;
        let Self {
            rows,
            cols,
            width,
            tables,
            indices,
            scales,
            ..
        } = *self;
        let mut w = start(rows, cols, limit)?;
        let zero = w.word(0)?;
        for (r, row) in indices.chunks_exact(stride).enumerate() {
            let mut sums = BTreeMap::new();
            for (j, block) in row.chunks_exact(tables.len()).enumerate() {
                for i in 0..width.min(cols - j * width) {
                    let at = w.index(j * width + i)?;
                    let x = w.read(0, at)?;
                    for (b, &code) in block.iter().enumerate() {
                        let sum = sums.entry((b, code as usize * width + i)).or_insert(zero);
                        *sum = w.binary("add", *sum, x)?;
                    }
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

fn decoded(row: &[u8], c: usize, z: i8) -> f32 {
    let digit = (row[c / 2] >> (4 * (c % 2))) & 15;
    let q = i16::from(digit) - 16 * i16::from(digit >> 3);
    f32::from(q - i16::from(z))
}

fn integer(w: &mut Writer, op: &str, a: usize, b: usize) -> Built<usize> {
    w.bind("i64", format!("support::{op}(v{a}, v{b})?"))
}

fn bounded(w: &mut Writer, input: usize, index: usize, min: i64, end: usize) -> Built<usize> {
    let at = w.index(index)?;
    let word = w.bind("i64", format!("support::read(v{input}, v{at})?"))?;
    let before = w.bind("i64", format!("support::bits_i64(0x{:016x})", min - 1))?;
    let limit = w.index(end)?;
    for (a, b) in [(before, word), (word, limit)] {
        let ok = w.bind("bool", format!("support::lt(v{a}, v{b})"))?;
        w.push(&format!(
            "support::need(v{ok}, support::Fault::IndexOutside)?;\n"
        ))?;
    }
    Ok(word)
}

impl Int4<'_> {
    /// Entry: activation, packed bytes and signed zero points widened
    /// exactly to i64, group scales, private output. One integer still
    /// contains both digits. Bind all validated storage before use.
    pub fn emit(&self, limit: usize) -> Built<Reordered> {
        let (stride, groups) = self.validate()?;
        let mut w = Writer::new(
            &[
                "&[W::F32]",
                "&[i64]",
                "&[i64]",
                "&[W::F32]",
                "&mut [W::F32]",
            ],
            limit,
        )?;
        for (arg, n) in [
            self.cols,
            self.packed.len(),
            self.zeros.len(),
            self.scales.len(),
            self.rows,
        ]
        .into_iter()
        .enumerate()
        {
            w.length(arg, n)?;
        }
        let zero = w.word(0)?;
        let sign = w.index(8)?;
        let radix = w.index(16)?;
        for r in 0..self.rows {
            let mut sum = zero;
            for k in 0..groups {
                let g = r * groups + k;
                let z = bounded(&mut w, 2, g, -8, 8)?;
                let mut partial = zero;
                let first = k * self.group;
                for c in first..self.cols.min(first.saturating_add(self.group)) {
                    let bound = if c + 1 == self.cols && c % 2 == 0 {
                        16
                    } else {
                        256
                    };
                    let pair = bounded(&mut w, 1, r * stride + c / 2, 0, bound)?;
                    let d = integer(&mut w, if c % 2 == 0 { "rem" } else { "quot" }, pair, radix)?;
                    let negative = integer(&mut w, "quot", d, sign)?;
                    let correction = integer(&mut w, "mul", negative, radix)?;
                    let q = integer(&mut w, "sub", d, correction)?;
                    let delta = integer(&mut w, "sub", q, z)?;
                    let narrow = w.bind("i32", format!("support::scalar_i32(v{delta})?"))?;
                    let coefficient = w.bind("W::F32", format!("W::exact32(v{narrow})?"))?;
                    let at = w.index(c)?;
                    let x = w.read(0, at)?;
                    let term = w.binary("mul", x, coefficient)?;
                    partial = w.binary("add", partial, term)?;
                }
                let at = w.index(g)?;
                let scale = w.read(3, at)?;
                let contribution = w.binary("mul", partial, scale)?;
                sum = w.binary("add", sum, contribution)?;
            }
            let at = w.index(r)?;
            w.write(4, at, sum)?;
        }
        Ok(Reordered {
            package: w.finish()?,
        })
    }
}

impl Codebook<'_> {
    /// Entry: activation, indices widened exactly to i64, consecutive
    /// row-major tables, optional row scales, private output. Bind these
    /// inputs to the validated immutable weights before use.
    pub fn emit(&self, limit: usize) -> Built<Reordered> {
        let stride = self.validate()?;
        let mut args = vec!["&[W::F32]", "&[i64]", "&[W::F32]"];
        if self.scales.is_some() {
            args.push("&[W::F32]");
        }
        let out = args.len();
        args.push("&mut [W::F32]");
        let mut w = Writer::new(&args, limit)?;
        let tables = self.tables.len();
        let size = product(self.entries, self.width)?;
        w.length(0, self.cols)?;
        w.length(1, self.indices.len())?;
        w.length(2, product(tables, size)?)?;
        if self.scales.is_some() {
            w.length(3, self.rows)?;
        }
        w.length(out, self.rows)?;
        let zero = w.word(0)?;
        let no = w.bind("bool", "false".into())?;
        let yes = w.bind("bool", "true".into())?;
        let entries = w.index(self.entries)?;
        let width = w.index(self.width)?;
        for r in 0..self.rows {
            let sum = w.carry(zero)?;
            for b in 0..tables {
                let mut codes = Vec::new();
                for j in 0..self.cols.div_ceil(self.width) {
                    codes.push(bounded(
                        &mut w,
                        1,
                        r * stride + j * tables + b,
                        0,
                        self.entries,
                    )?);
                }
                let key = w.begin_loop(entries)?;
                let base = integer(&mut w, "mul", key, width)?;
                for i in 0..self.width.min(self.cols) {
                    let partial = w.carry(zero)?;
                    let used = w.mutable("bool", no)?;
                    for (j, &code) in codes.iter().enumerate() {
                        if i >= self.cols - j * self.width {
                            break;
                        }
                        let same = w.bind("bool", format!("support::eq(v{code}, v{key})"))?;
                        w.push(&format!("if v{same} {{\n"))?;
                        let at = w.index(j * self.width + i)?;
                        let x = w.read(0, at)?;
                        let next = w.binary("add", partial, x)?;
                        w.push(&format!(
                            "v{partial} = v{next};\nv{used} = v{yes};\n}} else {{\n}}\n"
                        ))?;
                    }
                    // Never touch unused table words, even in the short tail.
                    w.push(&format!("if v{used} {{\n"))?;
                    let offset = w.index(b * size + i)?;
                    let at = integer(&mut w, "add", base, offset)?;
                    let coefficient = w.read(2, at)?;
                    let term = w.binary("mul", partial, coefficient)?;
                    let next = w.binary("add", sum, term)?;
                    w.push(&format!("v{sum} = v{next};\n}} else {{\n}}\n"))?;
                }
                w.push("}\n")?;
            }
            let at = w.index(r)?;
            let result = if self.scales.is_some() {
                let scale = w.read(3, at)?;
                w.binary("mul", sum, scale)?
            } else {
                sum
            };
            w.write(out, at, result)?;
        }
        Ok(Reordered {
            package: w.finish()?,
        })
    }
}
