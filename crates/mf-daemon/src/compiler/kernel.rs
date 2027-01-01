//! Selection for a dense, disjoint, little-endian binary pointwise operation.
//! This screen runs before issue and does not perform the operation.
use mf_air::se3::Digest;
use mf_air::v3_types::DType;
use std::ops::Range;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kernel {
    Plain,
    Vector { lanes: u64, alignment: u64 },
}

/// Concrete binding within one pool. The output follows the two inputs.
#[derive(Clone, Copy, Debug)]
pub struct Operand<'a> {
    pub device: Digest,
    pub dtype: DType,
    pub shape: &'a [u64],
    pub byte_strides: &'a [i64],
    pub offset: u64,
    pub capacity: u64,
    pub writable: bool,
}

pub struct BinaryGuard<'a> {
    pub operation: &'a str,
    pub shape: &'a [u64],
    pub device: Digest,
    /// Immutable snapshot for guards. Never inspect output words.
    pub pool: &'a [u8],
    pub base_alignment: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GuardError {
    Operation,
    Count,
    Device,
    Shape,
    Type,
    Stride,
    Span,
    Alignment,
    Overlap,
    ReadOnly,
    Support,
}

impl std::fmt::Display for GuardError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Operation => "Choose a covered binary pointwise operation.",
            Self::Count => "Supply two operands and one destination in order.",
            Self::Device => "Bind all operands on the selected device.",
            Self::Shape => "Match each extent to the planned shape.",
            Self::Type => "Use binary32 for both inputs and the result.",
            Self::Stride => "Bind contiguous row-major operands with byte strides.",
            Self::Span => "Check the shape, buffer offsets and available byte counts.",
            Self::Alignment => "Align the pool and all operands to binary32 words.",
            Self::Overlap => "Provide disjoint storage for every operand.",
            Self::ReadOnly => "Bind a writable destination.",
            Self::Support => "Obtain current support for this device and kernel.",
        })
    }
}
impl std::error::Error for GuardError {}

const WORD: u64 = size_of::<f32>() as u64;

impl BinaryGuard<'_> {
    fn aligned(&self, arg: &Operand<'_>, alignment: u64) -> bool {
        alignment > 0
            && self.base_alignment > 0
            && self.base_alignment.is_multiple_of(alignment)
            && arg.offset.is_multiple_of(alignment)
    }

    fn span(&self, arg: &Operand<'_>) -> Result<Range<usize>, GuardError> {
        if arg.device != self.device {
            return Err(GuardError::Device);
        }
        if arg.dtype != DType::F32 {
            return Err(GuardError::Type);
        }
        if arg.shape != self.shape {
            return Err(GuardError::Shape);
        }
        if arg.byte_strides.len() != self.shape.len() {
            return Err(GuardError::Stride);
        }
        let mut size = WORD;
        for (&dim, &stride) in self.shape.iter().zip(arg.byte_strides).rev() {
            if u64::try_from(stride) != Ok(size) {
                return Err(GuardError::Stride);
            }
            size = size.checked_mul(dim).ok_or(GuardError::Span)?;
        }
        if !self.aligned(arg, WORD) {
            return Err(GuardError::Alignment);
        }
        if size > arg.capacity
            || arg
                .offset
                .checked_add(arg.capacity)
                .is_none_or(|n| n > self.pool.len() as u64)
        {
            return Err(GuardError::Span);
        }
        Ok(arg.offset as usize..(arg.offset + size) as usize)
    }

    /// JOIN: opening RegionSupport. The caller resolves the exact operation,
    /// inventory epoch, driver, device and candidate in this request. A
    /// fallback has a separate query. No answer grants execution authority.
    pub fn choose(
        &self,
        args: &[Operand<'_>],
        specialized: Option<Kernel>,
        mut supported: impl FnMut(Digest, Kernel) -> bool,
    ) -> Result<Kernel, GuardError> {
        if !matches!(
            self.operation,
            "core.tensor/add@1" | "core.tensor/sub@1" | "core.tensor/mul@1" | "core.tensor/div@1"
        ) {
            return Err(GuardError::Operation);
        }
        let [a, b, out] = args else {
            return Err(GuardError::Count);
        };
        let ranges = [self.span(a)?, self.span(b)?, self.span(out)?];
        if !out.writable {
            return Err(GuardError::ReadOnly);
        }
        for (i, x) in ranges.iter().enumerate() {
            if !x.is_empty()
                && ranges[..i]
                    .iter()
                    .any(|y| x.start < y.end && y.start < x.end)
            {
                return Err(GuardError::Overlap);
            }
        }
        let words = ranges[0].len() as u64 / WORD;
        if let Some(k @ Kernel::Vector { lanes, alignment }) = specialized
            && lanes > 0
            && words > 0
            && words.is_multiple_of(lanes)
            && args.iter().all(|arg| self.aligned(arg, alignment))
            && supported(self.device, k)
            && ranges[..2].iter().all(|r| {
                self.pool[r.clone()]
                    .chunks_exact(size_of::<f32>())
                    .all(|word| {
                        f32::from_le_bytes(word.try_into().expect("one binary32 word")).is_finite()
                    })
            })
        {
            return Ok(k);
        }
        if supported(self.device, Kernel::Plain) {
            Ok(Kernel::Plain)
        } else {
            Err(GuardError::Support)
        }
    }
}
