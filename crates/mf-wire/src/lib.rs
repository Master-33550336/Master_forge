#![forbid(unsafe_code)]
//! Versioned, uncompressed protobuf records. Framing belongs to the transport:
//! check the declared size with [Codec::check_length] before reserving memory.
//! Bind a new codec to the agreed features after the hello. Neither negotiation
//! nor a decoded record conveys authorization. Never hash frames as identities.
use mf_types::{
    Amount, ErrorCode, Intent, ObjectId, ProjectId, Reason, Receipt, RequestId, RevisionId, VERSION,
};
use prost::Message as _;
mod canonical;
pub mod record;
mod scan;
mod stream;
mod pb {
    include!("../generated/forge.v1.rs");
}
use pb::frame::Body;
pub use scan::ReplyBuffer;
pub use stream::StreamError;

pub const MAX_BYTES: usize = 16 * 1024 * 1024;
pub const MAX_DEPTH: usize = 32;
pub const MAX_FEATURES: usize = 64;
pub const MAX_OBJECTS: usize = 1024;
/// Entries of one table of a design proposal (choice).
pub const MAX_NODES: usize = 65_536;
/// Operands, parts or parameters of one entry (choice).
pub const MAX_LINKS: usize = 4096;
/// Bytes of one text field (choice).
pub const MAX_TEXT: usize = 4096;
/// Bytes of one piece of output or of one contract (choice).
pub const MAX_PART_BYTES: usize = 1024 * 1024;
pub const SUBMIT: u32 = 1;
pub const WATCH: u32 = 2;
pub const VIEW: u32 = 3;
pub const WORKER: u32 = 4;
pub const SITE: u32 = 5;
/// Grants, leases, reservations and campaign pins.
pub const LEDGER: u32 = 6;
/// The worker protocol and the facts after a stop.
pub const JOBS: u32 = 7;
/// Obligations, contracts and evidence.
pub const CHECKS: u32 = 8;
/// Design proposals and the answers of the test transport.
pub const DESIGNS: u32 = 9;
/// Counted contract records with versioned names and exact family digests.
pub const CONTRACTS: u32 = 10;
pub const ALL: &[u32] = &[
    SUBMIT, WATCH, VIEW, WORKER, SITE, LEDGER, JOBS, CHECKS, DESIGNS, CONTRACTS,
];

#[derive(Debug, Clone, PartialEq)]
pub struct Frame {
    pub request: RequestId,
    pub body: Message,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClientHello {
    pub offered: Vec<u32>,
    pub required: Vec<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WriterRecord([u8; 68]);
impl WriterRecord {
    /// Check the layout and version. Only the broker can confirm the commit.
    pub fn checked(raw: [u8; 68]) -> Result<Self, Reason> {
        Receipt::read(&raw)?;
        Ok(Self(raw))
    }

    pub fn read(&self) -> Receipt<'_> {
        Receipt::read(&self.0).expect("validated on receipt")
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Message {
    Negotiate(ClientHello),
    Features(Vec<u32>),
    Submit(Intent),
    Receipt(WriterRecord),
    Watch {
        project: ProjectId,
        incarnation: u64,
        after_seq: u64,
    },
    Event {
        project: ProjectId,
        incarnation: u64,
        sequence: u64,
        detail: String,
    },
    GetView {
        project: ProjectId,
        viewport: u64,
        page: u64,
    },
    Summary {
        objects: Vec<ObjectId>,
        watermark: u64,
    },
    Worker {
        attempt: u64,
        input: ObjectId,
    },
    Site {
        attempt: u64,
        sequence: u64,
        output: ObjectId,
    },
    Failure {
        code: ErrorCode,
        detail: String,
    },
    Grant(record::Grant),
    Lease(record::Lease),
    Reservation(record::Reservation),
    Pin(record::Pin),
    Assignment(record::Assignment),
    Call(record::Call),
    Heartbeat(record::Heartbeat),
    Chunk(record::Chunk),
    Final(record::Final),
    Capture(record::Capture),
    Fact(record::Fact),
    Obligation(record::Obligation),
    Contract(record::Contract),
    Evidence(record::Evidence),
    Proposal(record::Proposal),
    ProposalAnswer(record::ProposalAnswer),
    /// A complete mf_types::records::Record in its canonical representation.
    Canonical(Vec<u8>),
}

#[derive(Debug)]
pub struct Codec {
    bytes: usize,
    depth: usize,
    features: Vec<u32>,
    worker: Option<mf_types::records::WorkerAgreement>,
}
fn unique(ids: &[u32]) -> Result<(), Reason> {
    if ids.len() > MAX_FEATURES {
        return Err(Reason::Count);
    }
    for (i, id) in ids.iter().enumerate() {
        if ids[..i].contains(id) {
            return Err(Reason::Duplicate);
        }
    }
    Ok(())
}
fn subset(required: &[u32], available: &[u32]) -> Result<(), Reason> {
    unique(required)?;
    if !required.iter().all(|n| available.contains(n)) {
        return Err(Reason::Required);
    }
    Ok(())
}
impl Codec {
    pub fn new(bytes: usize, depth: usize, features: &[u32]) -> Result<Self, Reason> {
        if !(1..=MAX_BYTES).contains(&bytes) {
            return Err(Reason::Size);
        }
        if !(1..=MAX_DEPTH).contains(&depth) {
            return Err(Reason::Depth);
        }
        subset(features, ALL)?;
        Ok(Self {
            bytes,
            depth,
            features: features.to_vec(),
            worker: None,
        })
    }
    pub fn check_length(&self, len: usize) -> Result<(), Reason> {
        if len > self.bytes {
            return Err(Reason::Size);
        }
        Ok(())
    }
    pub fn negotiate(&self, hello: &ClientHello) -> Result<Vec<u32>, Reason> {
        unique(&hello.offered)?;
        subset(&hello.required, &hello.offered)?;
        subset(&hello.required, &self.features)?;
        Ok(hello
            .offered
            .iter()
            .filter(|id| self.features.contains(id))
            .copied()
            .collect())
    }
    /// Check a decoded reply against the original offer before using it.
    pub fn check_reply(&self, hello: &ClientHello, reply: &[u32]) -> Result<(), Reason> {
        let available = self.negotiate(hello)?;
        subset(reply, &available)?;
        subset(&hello.required, reply)
    }
    fn validate(&self, frame: &Frame) -> Result<(), Reason> {
        use Message::*;
        let (feature, depth) = match &frame.body {
            Negotiate(h) => {
                self.negotiate(h)?;
                (None, 2)
            }
            Features(ids) => {
                subset(ids, &self.features)?;
                (None, 2)
            }
            Submit(i) => {
                if i.request != frame.request {
                    return Err(Reason::Malformed);
                }
                (Some(SUBMIT), 4)
            }
            Receipt(r) => {
                if r.read().request() != frame.request {
                    return Err(Reason::InvalidReceipt);
                }
                (Some(SUBMIT), 2)
            }
            Watch { .. } | Event { .. } => (Some(WATCH), 2),
            Summary { objects, .. } => {
                if objects.len() > MAX_OBJECTS {
                    return Err(Reason::Count);
                }
                (Some(VIEW), 2)
            }
            GetView { .. } => (Some(VIEW), 2),
            Worker { .. } => (Some(WORKER), 2),
            Site { .. } => (Some(SITE), 2),
            Failure { .. } => (None, 2),
            Grant(_) | Lease(_) | Reservation(_) | Pin(_) => (Some(LEDGER), 4),
            Assignment(_) | Call(_) | Heartbeat(_) | Chunk(_) | Final(_) | Capture(_) | Fact(_) => {
                (Some(JOBS), 4)
            }
            Obligation(_) | Contract(_) | Evidence(_) => (Some(CHECKS), 4),
            Proposal(_) | ProposalAnswer(_) => (Some(DESIGNS), 4),
            Canonical(bytes) => {
                self.check_canonical(bytes)?;
                (Some(CONTRACTS), 2)
            }
        };
        if depth > self.depth {
            return Err(Reason::Depth);
        }
        if feature.is_some_and(|n| !self.features.contains(&n)) {
            return Err(Reason::Required);
        }
        record::check(&frame.body)
    }
    pub fn encode(&self, frame: Frame) -> Result<Vec<u8>, Reason> {
        self.validate(&frame)?;
        let raw = pb::Frame {
            version: Some(VERSION),
            request_id: Some(frame.request.raw().to_le_bytes().to_vec()),
            body: Some(frame.body.into()),
        };
        self.check_length(raw.encoded_len())?;
        let bytes = raw.encode_to_vec();
        // The same limits hold in both directions.
        scan::check(&bytes, self.depth)?;
        Ok(bytes)
    }
    pub fn decode(&self, bytes: &[u8]) -> Result<Frame, Reason> {
        self.decode_buffer(bytes)
    }
    /// Let Prost share the input while it copies bytes into the record.
    pub fn decode_owned(&self, bytes: Vec<u8>) -> Result<Frame, Reason> {
        self.decode_buffer(prost::bytes::Bytes::from(bytes))
    }
    fn decode_buffer(&self, bytes: impl prost::bytes::Buf + AsRef<[u8]>) -> Result<Frame, Reason> {
        self.check_length(bytes.as_ref().len())?;
        scan::check(bytes.as_ref(), self.depth)?;
        let raw = pb::Frame::decode(bytes).map_err(|_| Reason::Malformed)?;
        if need(raw.version)? != VERSION {
            return Err(Reason::Version);
        }
        let request = RequestId::from_raw(u128::from_le_bytes(array(raw.request_id)?));
        let frame = Frame {
            request,
            body: unpack(need(raw.body)?, request)?,
        };
        self.validate(&frame)?;
        Ok(frame)
    }
}

fn amount_parts(amount: Amount) -> (pb::Unit, i128, i32) {
    let unit = match amount {
        Amount::Bytes(_) => pb::Unit::Bytes,
        Amount::Tokens(_) => pb::Unit::Tokens,
        Amount::Joules(_) => pb::Unit::Joules,
        Amount::Seconds(_) => pb::Unit::Seconds,
    };
    let (m, e) = amount.parts();
    (unit, m, e)
}

/// Fixed-width submission fields for the writer's replay check.
pub fn amount_bytes(amount: Amount) -> [u8; 24] {
    let (unit, m, e) = amount_parts(amount);
    let mut out = [0; 24];
    out[..4].copy_from_slice(&(unit as u32).to_le_bytes());
    out[4..20].copy_from_slice(&m.to_le_bytes());
    out[20..].copy_from_slice(&e.to_le_bytes());
    out
}

impl From<Message> for Body {
    fn from(msg: Message) -> Self {
        use Message::*;
        match msg {
            Negotiate(ClientHello { offered, required }) => {
                Self::Negotiate(pb::ClientHello { offered, required })
            }
            Features(agreed) => Self::Features(pb::Features { agreed }),
            Submit(intent) => {
                let (unit, m, e) = amount_parts(intent.amount);
                let amount = pb::Amount {
                    unit: Some(unit as i32),
                    mantissa: Some(m.to_le_bytes().to_vec()),
                    exponent: Some(e),
                };
                let command = pb::Command {
                    project: Some(intent.project.raw()),
                    object: Some(intent.object.as_bytes().to_vec()),
                    amount: Some(amount),
                };
                Self::Submit(pb::Submit {
                    command: Some(command),
                    if_match: Some(intent.if_match.raw()),
                })
            }
            Receipt(r) => Self::Receipt(pb::Receipt {
                writer_record: Some(r.0.to_vec()),
            }),
            Watch {
                project,
                incarnation,
                after_seq,
            } => Self::Watch(pb::Watch {
                project: Some(project.raw()),
                incarnation: Some(incarnation),
                after_seq: Some(after_seq),
            }),
            Event {
                project,
                incarnation,
                sequence,
                detail,
            } => Self::Event(pb::Event {
                project: Some(project.raw()),
                incarnation: Some(incarnation),
                sequence: Some(sequence),
                detail: Some(detail),
            }),
            GetView {
                project,
                viewport,
                page,
            } => Self::GetView(pb::GetView {
                project: Some(project.raw()),
                viewport: Some(viewport),
                page: Some(page),
            }),
            Summary { objects, watermark } => Self::Summary(pb::Summary {
                objects: objects.iter().map(|id| id.as_bytes().to_vec()).collect(),
                watermark: Some(watermark),
            }),
            Worker { attempt, input } => Self::Worker(pb::Worker {
                attempt: Some(attempt),
                input_object: Some(input.as_bytes().to_vec()),
            }),
            Site {
                attempt,
                sequence,
                output,
            } => Self::Site(pb::Site {
                attempt: Some(attempt),
                sequence: Some(sequence),
                output_object: Some(output.as_bytes().to_vec()),
            }),
            Failure { code, detail } => Self::Failure(pb::Failure {
                code: Some(code.get()),
                detail: Some(detail),
            }),
            Grant(r) => Self::Grant(r),
            Lease(r) => Self::Lease(r),
            Reservation(r) => Self::Reservation(r),
            Pin(r) => Self::Pin(r),
            Assignment(r) => Self::Assignment(r),
            Call(r) => Self::Call(r),
            Heartbeat(r) => Self::Heartbeat(r),
            Chunk(r) => Self::Chunk(r),
            Final(r) => Self::Final(r),
            Capture(r) => Self::Capture(r),
            Fact(r) => Self::Fact(r),
            Obligation(r) => Self::Obligation(r),
            Contract(r) => Self::Contract(r),
            Evidence(r) => Self::Evidence(r),
            Proposal(r) => Self::Proposal(r),
            ProposalAnswer(r) => Self::ProposalAnswer(r),
            Canonical(bytes) => Self::Canonical(bytes),
        }
    }
}
fn need<T>(v: Option<T>) -> Result<T, Reason> {
    v.ok_or(Reason::Missing)
}
fn array<const N: usize>(v: Option<Vec<u8>>) -> Result<[u8; N], Reason> {
    need(v)?.try_into().map_err(|_| Reason::Malformed)
}
fn object(data: Option<Vec<u8>>) -> Result<ObjectId, Reason> {
    Ok(ObjectId::from_bytes(
        array(data).map_err(|_| Reason::Digest)?,
    ))
}
fn unpack(body: Body, request: RequestId) -> Result<Message, Reason> {
    use Message::*;
    Ok(match body {
        Body::Negotiate(h) => Negotiate(ClientHello {
            offered: h.offered,
            required: h.required,
        }),
        Body::Features(f) => Features(f.agreed),
        Body::Submit(s) => {
            let cmd = need(s.command)?;
            let a = need(cmd.amount)?;
            let unit = a.unit.ok_or(Reason::Unit)?;
            pb::Unit::try_from(unit).map_err(|_| Reason::UnknownEnum)?;
            let amount = Amount::from_parts(
                unit as u32,
                i128::from_le_bytes(array(a.mantissa)?),
                need(a.exponent)?,
            )?;
            Submit(Intent {
                project: ProjectId::from_raw(need(cmd.project)?),
                request,
                if_match: RevisionId::from_raw(need(s.if_match)?),
                object: object(cmd.object)?,
                amount,
            })
        }
        Body::Receipt(r) => {
            let raw = array(r.writer_record)?;
            mf_types::Receipt::read(&raw)?;
            Receipt(WriterRecord(raw))
        }
        Body::Watch(w) => Watch {
            project: ProjectId::from_raw(need(w.project)?),
            incarnation: need(w.incarnation)?,
            after_seq: need(w.after_seq)?,
        },
        Body::Event(e) => Event {
            project: ProjectId::from_raw(need(e.project)?),
            incarnation: need(e.incarnation)?,
            sequence: need(e.sequence)?,
            detail: need(e.detail)?,
        },
        Body::GetView(v) => GetView {
            project: ProjectId::from_raw(need(v.project)?),
            viewport: need(v.viewport)?,
            page: need(v.page)?,
        },
        Body::Summary(s) => Summary {
            objects: s
                .objects
                .into_iter()
                .map(|id| object(Some(id)))
                .collect::<Result<_, _>>()?,
            watermark: need(s.watermark)?,
        },
        Body::Worker(w) => Worker {
            attempt: need(w.attempt)?,
            input: object(w.input_object)?,
        },
        Body::Site(s) => Site {
            attempt: need(s.attempt)?,
            sequence: need(s.sequence)?,
            output: object(s.output_object)?,
        },
        Body::Failure(f) => Failure {
            code: ErrorCode::from_number(need(f.code)?).ok_or(Reason::UnknownEnum)?,
            detail: need(f.detail)?,
        },
        Body::Grant(r) => Grant(r),
        Body::Lease(r) => Lease(r),
        Body::Reservation(r) => Reservation(r),
        Body::Pin(r) => Pin(r),
        Body::Assignment(r) => Assignment(r),
        Body::Call(r) => Call(r),
        Body::Heartbeat(r) => Heartbeat(r),
        Body::Chunk(r) => Chunk(r),
        Body::Final(r) => Final(r),
        Body::Capture(r) => Capture(r),
        Body::Fact(r) => Fact(r),
        Body::Obligation(r) => Obligation(r),
        Body::Contract(r) => Contract(r),
        Body::Evidence(r) => Evidence(r),
        Body::Proposal(r) => Proposal(r),
        Body::ProposalAnswer(r) => ProposalAnswer(r),
        Body::Canonical(bytes) => Canonical(bytes),
    })
}

/// The local service uses the checked Frame envelope in both directions.
pub mod service {
    include!("../generated/forge.service.v1.rs");

    use crate::{ALL, Codec, Frame, MAX_BYTES, MAX_DEPTH};
    use prost::bytes::{Buf, BufMut};
    use tonic::{
        Status,
        codec::{DecodeBuf, Decoder, EncodeBuf, Encoder},
    };

    /// Descriptors identify operations. Authorization always belongs to the broker.
    pub struct Descriptor {
        pub method: Method,
        pub verb: &'static str,
        pub rpc: &'static str,
        pub streaming: bool,
    }

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum Access {
        LocalHandshake,
        CommitIntent,
        ProjectRead,
    }

    impl Method {
        pub fn access(self) -> Access {
            match self {
                Self::Negotiate => Access::LocalHandshake,
                Self::Submit => Access::CommitIntent,
                Self::Watch | Self::GetView => Access::ProjectRead,
            }
        }

        pub fn feature(self) -> Option<u32> {
            match self {
                Self::Negotiate => None,
                Self::Submit => Some(crate::SUBMIT),
                Self::Watch => Some(crate::WATCH),
                Self::GetView => Some(crate::VIEW),
            }
        }
    }

    /// View zero is the project object listing in catalog order.
    pub fn registered_viewport(id: u64) -> Result<u64, &'static str> {
        match id {
            0 => Ok(id),
            _ => Err("View unavailable for an unknown viewport. Use 0 for the project listing."),
        }
    }

    pub const SOCKET: &str = "control.sock";
    pub const SESSION: &str = "mf-session-bin";
    pub const NONCE_BYTES: usize = 16;

    pub fn peer_allowed(account: u32, peer: Option<u32>) -> bool {
        peer == Some(account)
    }

    /// Tunable control budgets.
    #[derive(Clone, Copy)]
    pub struct Limits {
        pub frame_bytes: u32,
        pub rpc_ms: u32,
        pub streams_per_client: u32,
        pub clients: u32,
    }

    impl Default for Limits {
        fn default() -> Self {
            Self {
                // Bytes per frame. Fits a page of 1024 object handles.
                frame_bytes: 64 * 1024,
                // Milliseconds per local call or idle peer. Include scheduling
                // delays well beyond the measured 46.2 microsecond p99.
                rpc_ms: 5000,
                // Concurrent streams per client. One per control call.
                streams_per_client: 4,
                // Concurrent clients. Budget 8 MiB of frame data per direction.
                clients: 32,
            }
        }
    }
    impl Limits {
        pub fn deadline(self) -> std::time::Duration {
            std::time::Duration::from_millis(self.rpc_ms.into())
        }
        pub fn validate(self) -> Result<(), &'static str> {
            for (value, bound, name) in [
                (self.frame_bytes, MAX_BYTES as u32, "frame_bytes"),
                (self.rpc_ms, 60_000, "rpc_ms"),
                (self.streams_per_client, 64, "streams_per_client"),
                (self.clients, 256, "clients"),
            ] {
                if !(1..=bound).contains(&value) {
                    return Err(name);
                }
            }
            Ok(())
        }
    }

    // Tonic enforces the configured length before allocating a frame. Keep
    // the wire scan before Prost too, including duplicate and depth checks.
    struct FrameCodec {
        wire: Codec,
    }
    impl Default for FrameCodec {
        fn default() -> Self {
            Self {
                wire: Codec::new(MAX_BYTES, MAX_DEPTH, ALL).expect("built-in wire limits"),
            }
        }
    }
    impl FrameCodec {
        fn read(&self, bytes: &[u8]) -> Result<Frame, mf_types::Reason> {
            self.wire.decode(bytes)
        }
    }
    impl tonic::codec::Codec for FrameCodec {
        type Encode = Frame;
        type Decode = Frame;
        type Encoder = Self;
        type Decoder = Self;
        fn encoder(&mut self) -> Self {
            Self::default()
        }
        fn decoder(&mut self) -> Self {
            Self::default()
        }
    }
    impl Encoder for FrameCodec {
        type Item = Frame;
        type Error = Status;
        fn encode(&mut self, item: Frame, dst: &mut EncodeBuf<'_>) -> Result<(), Status> {
            let bytes = self
                .wire
                .encode(item)
                .map_err(|e| Status::invalid_argument(e.to_string()))?;
            dst.put_slice(&bytes);
            Ok(())
        }
    }
    impl Decoder for FrameCodec {
        type Item = Frame;
        type Error = Status;
        fn decode(&mut self, src: &mut DecodeBuf<'_>) -> Result<Option<Frame>, Status> {
            let bytes = src.copy_to_bytes(src.remaining());
            self.read(&bytes).map(Some).map_err(|e| match e {
                mf_types::Reason::Version | mf_types::Reason::Required => {
                    Status::failed_precondition(e.to_string())
                }
                _ => Status::invalid_argument(e.to_string()),
            })
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use crate::{ClientHello, Frame, Message, SUBMIT, pb};
        use mf_types::RequestId;
        use tonic_prost::prost::Message as _;

        #[test]
        fn control_frames_are_checked_before_prost_decoding() {
            let id = RequestId::from_raw(1);
            let hello = Frame {
                request: id,
                body: Message::Negotiate(ClientHello {
                    offered: vec![SUBMIT],
                    required: vec![SUBMIT],
                }),
            };
            let bytes = FrameCodec::default().wire.encode(hello.clone()).unwrap();
            let raw = pb::Frame::decode(bytes.as_slice()).unwrap();
            assert_eq!(raw.version, Some(mf_types::VERSION));
            assert_eq!(raw.request_id.unwrap(), id.raw().to_le_bytes());
            assert!(matches!(raw.body, Some(pb::frame::Body::Negotiate(_))));
            let mut duplicate = bytes;
            duplicate.extend_from_slice(&[8, 1]);
            assert!(pb::Frame::decode(duplicate.as_slice()).is_ok());
            assert!(FrameCodec::default().read(&duplicate).is_err());
        }

        #[test]
        fn descriptors_match_the_control_contract() {
            use Access::*;
            let expected = [
                ("Negotiate", "negotiate", false, LocalHandshake, None),
                ("Submit", "submit", false, CommitIntent, Some(SUBMIT)),
                ("Watch", "watch", true, ProjectRead, Some(crate::WATCH)),
                ("GetView", "get-view", false, ProjectRead, Some(crate::VIEW)),
            ];
            assert_eq!(COMMANDS.len(), expected.len());
            for (d, expected) in COMMANDS.iter().zip(expected) {
                assert_eq!(
                    (
                        d.rpc,
                        d.verb,
                        d.streaming,
                        d.method.access(),
                        d.method.feature()
                    ),
                    expected
                );
            }
            // Local consent actions are never remote commands or tools.
            for trusted in ["connect", "disconnect", "ai-mode-off"] {
                assert!(!COMMANDS.iter().any(|d| d.verb == trusted));
            }
        }

        #[test]
        fn invalid_control_limits_name_the_setting() {
            let defaults = Limits::default();
            assert_eq!(defaults.validate(), Ok(()));
            for n in [0, u32::MAX] {
                for (limits, name) in [
                    (
                        Limits {
                            frame_bytes: n,
                            ..defaults
                        },
                        "frame_bytes",
                    ),
                    (
                        Limits {
                            rpc_ms: n,
                            ..defaults
                        },
                        "rpc_ms",
                    ),
                    (
                        Limits {
                            streams_per_client: n,
                            ..defaults
                        },
                        "streams_per_client",
                    ),
                    (
                        Limits {
                            clients: n,
                            ..defaults
                        },
                        "clients",
                    ),
                ] {
                    assert_eq!(limits.validate(), Err(name));
                }
            }
        }
    }
}
