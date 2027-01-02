//! Data only. A receipt here is a borrowed report of a write. The writer
//! must resolve the reference again before using it for any effect.
use crate::{
    Area, Bytes, Dyadic, ErrorCode, Joules, MeaningDigest, ObjectId, ProjectId, RequestId,
    RevisionId, Seconds, SemDigest, Tokens,
};
use std::fmt;

pub const VERSION: u32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u16)]
pub enum Reason {
    Digest = 1,
    Unit,
    Negative,
    Inexact,
    InvalidReceipt,
    UnknownPurposeText,
    UnknownPurposeId,
    PurposeMismatch,
    UnknownNormalization,
    EmptyFields,
    ZeroShardLimit,
    MissingParquetProfile,
    WrongParquetProfile,
    UnexpectedParquetProfile,
    ShardPlanMismatch,
    RecordNeedsParquet,
    TokenDtypeMismatch,
    TokenCountMismatch,
    ShardRepresentationMismatch,
    ShardWithoutSpans,
    WrongShardCut,
    ShardSizeMismatch,
    ShardOffsetMismatch,
    RecordOffsetMismatch,
    WrongRawRange,
    EmptyRowSplit,
    RepeatedRow,
    AcceptedCountMismatch,
    WrongRowOrder,
    RowLengthMismatch,
    Version = 100,
    Size,
    Depth,
    Count,
    Required,
    Malformed,
    Duplicate,
    Missing,
    StaleHead,
    Denied,
    Quota,
    ExpiredCursor,
    Disconnected,
    UnknownEnum,
    ProposalTooLarge,
    Surplus,
}

impl Reason {
    pub const fn code(self) -> ErrorCode {
        let n = self as u16;
        ErrorCode::of(if n < 100 { Area::Types } else { Area::Wire }, n)
    }
}

impl fmt::Display for Reason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        use crate::records::RecipeError;
        let why = match self {
            Self::UnknownPurposeText => RecipeError::UnknownPurposeText.message(),
            Self::UnknownPurposeId => RecipeError::UnknownPurposeId.message(),
            Self::PurposeMismatch => RecipeError::PurposeMismatch.message(),
            Self::UnknownNormalization => RecipeError::UnknownNormalization.message(),
            Self::EmptyFields => RecipeError::EmptyFields.message(),
            Self::ZeroShardLimit => "ZeroShardLimit: set max_elements to at least one",
            Self::MissingParquetProfile => {
                "MissingParquetProfile: provide the ParquetProfile@1 blob ID for Parquet"
            }
            Self::WrongParquetProfile => {
                "WrongParquetProfile: use the blob ID of the exact ParquetProfile@1 record"
            }
            Self::UnexpectedParquetProfile => {
                "UnexpectedParquetProfile: omit the Parquet profile for token shards"
            }
            Self::ShardPlanMismatch => {
                "ShardPlanMismatch: use the exact shard plan from the manifest specification"
            }
            Self::RecordNeedsParquet => "RecordNeedsParquet: use Parquet for record data",
            Self::TokenDtypeMismatch => {
                "TokenDtypeMismatch: match the token width to the decoded u16 or u32 type"
            }
            Self::TokenCountMismatch => "TokenCountMismatch: provide one token per numeric element",
            Self::ShardRepresentationMismatch => {
                "ShardRepresentationMismatch: use the planned representation in every shard"
            }
            Self::ShardWithoutSpans => "ShardWithoutSpans: open a shard only when a span arrives",
            Self::WrongShardCut => {
                "WrongShardCut: cut at exactly max_elements and put the next span in a new shard"
            }
            Self::ShardSizeMismatch => {
                "ShardSizeMismatch: set the shard size to the sum of its span lengths"
            }
            Self::ShardOffsetMismatch => {
                "ShardOffsetMismatch: keep shard offsets contiguous from zero and within u64"
            }
            Self::RecordOffsetMismatch => {
                "RecordOffsetMismatch: keep record offsets contiguous from zero and within u64"
            }
            Self::WrongRawRange => {
                "WrongRawRange: keep the original byte range on every part of a row"
            }
            Self::EmptyRowSplit => "EmptyRowSplit: use exactly one span for an empty row",
            Self::RepeatedRow => "RepeatedRow: keep all parts of each occurrence together",
            Self::AcceptedCountMismatch => {
                "AcceptedCountMismatch: match the number of rows to the accepted count"
            }
            Self::WrongRowOrder => {
                "WrongRowOrder: include all accepted rows once in supplied order"
            }
            Self::RowLengthMismatch => {
                "RowLengthMismatch: match the span lengths to the original payload length"
            }
            Self::Digest => "use the expected digest kind and exactly 32 bytes",
            Self::Unit => "specify bytes, tokens, joules or seconds",
            Self::Negative => "use a nonnegative amount",
            Self::Inexact => "use an exact amount in canonical form without rounding",
            Self::InvalidReceipt => "request the original receipt from the writer",
            Self::Version => "negotiate a supported version",
            Self::Size => "reduce the frame size or use a handle",
            Self::Depth => "reduce the message nesting depth",
            Self::Count => "reduce the number of entries",
            Self::Required => "negotiate all required features before use",
            Self::Malformed => "check the frame encoding and length",
            Self::Duplicate => "supply each singular field and choice only once",
            Self::Missing => "supply all required fields",
            Self::StaleHead => "refresh the revision before retrying",
            Self::Denied => "check access with the project owner",
            Self::Quota => "reduce the request to fit the available quota",
            Self::ExpiredCursor => "reload the snapshot and resume from its watermark",
            Self::Disconnected => "reconnect and check the last confirmed sequence",
            Self::UnknownEnum => "use a known variant",
            Self::ProposalTooLarge => "split the design, one proposal holds at most 65,536 nodes",
            Self::Surplus => "leave out fields and repeats that this kind of record does not use",
        };
        write!(f, "MF{}: request refused, {why}", self.code().get())
    }
}
impl std::error::Error for Reason {}

/// Use only for the ordered root. A matching-only NaN view has no external codec.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OrderedRoot(pub SemDigest);

macro_rules! external {
    ($t:ty, $name:literal, $to:expr, $from:expr) => {
        impl $t {
            pub fn encode_external(&self) -> Vec<u8> {
                [
                    ($name.len() as u64).to_le_bytes().as_slice(),
                    $name,
                    ($to)(self).as_bytes(),
                ]
                .concat()
            }
            pub fn decode_external(bytes: &[u8]) -> Result<Self, Reason> {
                let data = bytes
                    .strip_prefix(&($name.len() as u64).to_le_bytes())
                    .and_then(|rest| rest.strip_prefix($name))
                    .ok_or(Reason::Digest)?;
                Ok(($from)(data.try_into().map_err(|_| Reason::Digest)?))
            }
        }
    };
}
external!(OrderedRoot, b"sem", |r: &OrderedRoot| r.0, |b| OrderedRoot(
    SemDigest::from_bytes(b)
));
external!(
    MeaningDigest,
    b"meaning",
    |d: &MeaningDigest| *d,
    MeaningDigest::from_bytes
);
external!(ObjectId, b"object", |d: &ObjectId| *d, ObjectId::from_bytes);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Amount {
    Bytes(Bytes),
    Tokens(Tokens),
    Joules(Joules),
    Seconds(Seconds),
}

impl Amount {
    /// Whole counts use exponent zero. Energy and time use reduced dyadics.
    pub fn from_parts(unit: u32, m: i128, e: i32) -> Result<Self, Reason> {
        if m < 0 {
            return Err(Reason::Negative);
        }
        match unit {
            1 | 2 => {
                if e != 0 {
                    return Err(Reason::Inexact);
                }
                let n = u64::try_from(m).map_err(|_| Reason::Inexact)?;
                Ok(if unit == 1 {
                    Self::Bytes(Bytes::new(n))
                } else {
                    Self::Tokens(Tokens::new(n))
                })
            }
            3 | 4 => {
                let value = Dyadic::from_parts(m, e).map_err(|_| Reason::Inexact)?;
                if (value.mantissa(), value.exponent()) != (m, e) {
                    return Err(Reason::Inexact);
                }
                if unit == 3 {
                    Joules::new(value).map(Self::Joules)
                } else {
                    Seconds::new(value).map(Self::Seconds)
                }
                .map_err(|_| Reason::Negative)
            }
            _ => Err(Reason::Unit),
        }
    }
    pub fn parts(self) -> (i128, i32) {
        let d = match self {
            Self::Bytes(n) => return (n.get().into(), 0),
            Self::Tokens(n) => return (n.get().into(), 0),
            Self::Joules(n) => n.get(),
            Self::Seconds(n) => n.get(),
        };
        (d.mantissa(), d.exponent())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Intent {
    pub project: ProjectId,
    pub request: RequestId,
    pub if_match: RevisionId,
    pub object: ObjectId,
    pub amount: Amount,
}
impl Intent {
    pub const fn version(&self) -> u32 {
        VERSION
    }
}

/// Borrowed, untrusted writer record. LE32 version, LE64 project,
/// LE128 request, LE64 committed revision, 32 raw object bytes.
/// Reading this never authenticates the writer or creates a grant.
#[derive(Debug)]
pub struct Receipt<'a>(&'a [u8; 68]);
impl<'a> Receipt<'a> {
    pub fn read(bytes: &'a [u8]) -> Result<Self, Reason> {
        let view = Self(bytes.try_into().map_err(|_| Reason::InvalidReceipt)?);
        if view.version() != VERSION {
            return Err(Reason::Version);
        }
        Ok(view)
    }
    pub fn version(&self) -> u32 {
        u32::from_le_bytes(self.0[..4].try_into().unwrap())
    }
    pub fn project(&self) -> ProjectId {
        ProjectId::from_raw(u64::from_le_bytes(self.0[4..12].try_into().unwrap()))
    }
    pub fn request(&self) -> RequestId {
        RequestId::from_raw(u128::from_le_bytes(self.0[12..28].try_into().unwrap()))
    }
    pub fn revision(&self) -> RevisionId {
        RevisionId::from_raw(u64::from_le_bytes(self.0[28..36].try_into().unwrap()))
    }
    pub fn object(&self) -> ObjectId {
        ObjectId::from_bytes(self.0[36..].try_into().unwrap())
    }
}
