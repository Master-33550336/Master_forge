//! Validate wire types, counts and depth over borrowed slices before Prost
//! materializes any untrusted field. Length-delimited unknowns are opaque.
use super::{MAX_FEATURES, MAX_LINKS, MAX_NODES, MAX_OBJECTS, MAX_PART_BYTES, MAX_TEXT, Reason};
use prost::Message;
use prost::encoding::decode_varint;
use prost_types::{
    DescriptorProto, EnumDescriptorProto, FileDescriptorSet, field_descriptor_proto::Type,
};
use std::sync::LazyLock;

struct Schema {
    messages: Vec<DescriptorProto>,
    enums: Vec<EnumDescriptorProto>,
}
static SCHEMA: LazyLock<Schema> = LazyLock::new(|| {
    let file = FileDescriptorSet::decode(include_bytes!("../generated/schema.bin").as_slice())
        .expect("checked-in schema")
        .file
        .remove(0);
    Schema {
        messages: file.message_type,
        enums: file.enum_type,
    }
});
/// The first body that is checked completely against the schema. Bodies before
/// it are the first records. They are unpacked by hand and keep their reasons.
const FIRST_STRICT: i32 = 14;

fn var(input: &mut &[u8]) -> Result<u64, Reason> {
    decode_varint(input).map_err(|_| Reason::Malformed)
}
fn take<'a>(input: &mut &'a [u8], n: usize) -> Result<&'a [u8], Reason> {
    let (part, tail) = input.split_at_checked(n).ok_or(Reason::Malformed)?;
    *input = tail;
    Ok(part)
}
fn list_limit(name: &str, field: &str) -> Result<usize, Reason> {
    Ok(match (name, field) {
        ("ClientHello", "offered" | "required") | ("Features", "agreed") => MAX_FEATURES,
        ("Summary" | "Grant", "objects")
        | ("Assignment" | "Call", "inputs")
        | ("Final", "outputs")
        | ("Capture", "outputs" | "state") => MAX_OBJECTS,
        ("Grant", "rights") => 9,
        ("Reservation", "upper")
        | ("Assignment", "limits" | "needs")
        | ("Heartbeat" | "Fact", "used") => 16,
        ("Assignment", "settings") | ("Obligation", "conditions") => 64,
        ("Value", "shape") | ("ValueType", "dimensions") => 32,
        ("Definition", "commutative") => 64,
        ("Node", "regions") => 2,
        ("Obligation", "needs")
        | ("ValueType", "parts")
        | ("Closed", "inputs")
        | ("Node", "operands")
        | ("Region", "parameters" | "results")
        | ("Proposal", "definitions" | "closed" | "origins")
        | ("Learning", "contexts" | "updates")
        | ("Update", "contexts") => MAX_LINKS,
        ("Proposal", "dimensions" | "types" | "nodes" | "regions")
        | ("Learning", "signals" | "parts")
        | ("Update", "signals" | "writes") => MAX_NODES,
        _ => return Err(Reason::Count),
    })
}
/// The only single fields that a strict record may leave out.
fn may_miss(name: &str, field: &str) -> bool {
    match name {
        "Dimension" | "ValueType" | "Role" | "Flow" => field != "kind",
        "Node" => !matches!(field, "type" | "setting"),
        "Call" => matches!(field, "artifact" | "seed" | "repeats"),
        "ExecReport" => !matches!(field, "case" | "repeats" | "nonfinite" | "wall_ns"),
        _ => matches!(
            (name, field),
            ("Grant", "parent")
                | ("Reservation" | "Final" | "Obligation", "reason")
                | ("Capture", "refusal")
                | ("Heartbeat", "report")
                | ("Fact", "object")
                | ("Definition", "length")
                | ("Update", "after")
                | ("Learning", "objective")
                | ("Proposal", "learning")
                | ("ProposalAnswer", "test_root" | "note")
        ),
    }
}
fn byte_length(name: &str, field: &str, n: usize) -> Result<(), Reason> {
    match (name, field) {
        ("Frame", "canonical") => Ok(()), // bounded by the frame and the record reader
        ("Value", "words") => Ok(()),     // checked against its shape
        ("Chunk", "data") | ("Contract", "body") if n <= MAX_PART_BYTES => Ok(()),
        ("Chunk", "data") | ("Contract", "body") => Err(Reason::Size),
        (_, "grant" | "parent" | "campaign") if n == 16 => Ok(()),
        (_, "grant" | "parent" | "campaign") => Err(Reason::Malformed),
        _ if n == 32 => Ok(()),
        _ => Err(Reason::Digest),
    }
}
/// Check the lengths in a worker reply as each field header arrives. Skip
/// unknown fields in Frame and Chunk without buffering their contents.
/// The finished record still goes through the full schema and codec checks.
#[derive(Default)]
pub struct ReplyBuffer {
    bytes: Vec<u8>,
    header: Vec<u8>,
    consumed: usize,
    value_left: usize,
    skip: bool,
    seen: Vec<(&'static str, i32)>,
    // End in the input, and the range of the length word in bytes.
    chunk: Option<(usize, std::ops::Range<usize>)>,
}

impl ReplyBuffer {
    pub fn consumed(&self) -> usize {
        self.consumed
    }

    pub fn push(&mut self, mut input: &[u8]) -> Result<(), Reason> {
        if input.len() > super::MAX_BYTES - self.consumed {
            return Err(Reason::Size);
        }
        while !input.is_empty() {
            if self.value_left != 0 {
                let n = self.value_left.min(input.len());
                if !self.skip {
                    // Grow with actual reads, never past the end of the field.
                    if self.bytes.len() + n > self.bytes.capacity() {
                        let grow = self.bytes.len().max(n).min(self.value_left);
                        self.bytes.reserve_exact(grow);
                    }
                    self.bytes.extend_from_slice(&input[..n]);
                }
                self.consumed += n;
                self.value_left -= n;
                input = &input[n..];
            } else {
                self.header.push(input[0]);
                self.consumed += 1;
                input = &input[1..];
                self.read_header()?;
            }
            if let Some((end, length)) = &self.chunk
                && self.consumed == *end
            {
                if self.value_left != 0 || !self.header.is_empty() {
                    return Err(Reason::Malformed);
                }
                // Skipping an extension inside Chunk shortens its envelope.
                let size = self.bytes.len() - length.end;
                let mut encoded = Vec::new();
                prost::encoding::encode_varint(size as u64, &mut encoded);
                if self.bytes[length.clone()] != encoded {
                    self.bytes.splice(length.clone(), encoded);
                }
                self.chunk = None;
            }
        }
        Ok(())
    }

    fn read_header(&mut self) -> Result<(), Reason> {
        use prost::encoding::{WireType, decode_key};
        let mut input = self.header.as_slice();
        let Ok((tag, wire)) = decode_key(&mut input) else {
            return incomplete(&self.header);
        };
        let key_len = self.header.len() - input.len();
        let size = match wire {
            WireType::Varint | WireType::LengthDelimited => {
                let Ok(n) = var(&mut input) else {
                    return incomplete(&self.header[key_len..]);
                };
                if wire == WireType::Varint {
                    0
                } else {
                    usize::try_from(n).map_err(|_| Reason::Size)?
                }
            }
            WireType::SixtyFourBit => 8,
            WireType::ThirtyTwoBit => 4,
            _ => return Err(Reason::Malformed),
        };
        let end = self.consumed.checked_add(size).ok_or(Reason::Size)?;
        if end > self.chunk.as_ref().map_or(super::MAX_BYTES, |c| c.0) {
            return Err(Reason::Size);
        }
        let name = if self.chunk.is_some() {
            "Chunk"
        } else {
            "Frame"
        };
        let field = SCHEMA
            .messages
            .iter()
            .find(|d| d.name() == name)
            .and_then(|d| d.field.iter().find(|f| f.number() == tag as i32));
        self.skip = field.is_none();
        self.value_left = size;
        if let Some(field) = field {
            // Frame and Chunk have no repeated fields. Count oneof members
            // together so a second part cannot occupy another full buffer.
            let slot = (name, field.oneof_index.unwrap_or(-field.number()));
            if self.seen.contains(&slot) {
                return Err(Reason::Duplicate);
            }
            self.seen.push(slot);
            let expected = match field.r#type() {
                Type::Uint32 | Type::Uint64 => WireType::Varint,
                _ => WireType::LengthDelimited,
            };
            if expected != wire {
                return Err(Reason::Malformed);
            }
            let start = self.bytes.len() + key_len;
            self.bytes.reserve_exact(self.header.len());
            self.bytes.extend_from_slice(&self.header);
            if wire == WireType::LengthDelimited {
                match (name, field.name()) {
                    ("Frame", "request_id") if size != size_of::<u128>() => {
                        return Err(Reason::Malformed);
                    }
                    ("Frame", "chunk") => {
                        self.chunk = Some((end, start..self.bytes.len()));
                        self.value_left = 0;
                    }
                    ("Chunk", "data") => byte_length(name, field.name(), size)?,
                    ("Chunk", "name") if size > MAX_TEXT => return Err(Reason::Size),
                    _ => {}
                }
            }
        }
        self.header.clear();
        Ok(())
    }

    pub fn finish(self, codec: &super::Codec) -> Result<super::Frame, Reason> {
        codec.check_length(self.consumed)?;
        if self.value_left != 0 || !self.header.is_empty() || self.chunk.is_some() {
            return Err(Reason::Malformed);
        }
        codec.decode_owned(self.bytes)
    }
}

// A protobuf word ends within ten bytes. Only a split word can need more input.
fn incomplete(word: &[u8]) -> Result<(), Reason> {
    if word.len() < 10 && word.iter().all(|b| b & 128 != 0) {
        Ok(())
    } else {
        Err(Reason::Malformed)
    }
}

fn inspect(
    schema: &[DescriptorProto],
    name: &str,
    mut input: &[u8],
    depth: usize,
    strict: bool,
) -> Result<(), Reason> {
    if depth == 0 {
        return Err(Reason::Depth);
    }
    let desc = schema
        .iter()
        .find(|d| d.name() == name)
        .ok_or(Reason::Malformed)?;
    let mut counts = vec![0usize; desc.field.len()];
    let mut choices = vec![false; desc.oneof_decl.len()];
    while !input.is_empty() {
        let key = u32::try_from(var(&mut input)?).map_err(|_| Reason::Malformed)?;
        let tag = (key >> 3) as i32;
        if tag == 0 {
            return Err(Reason::Malformed);
        }
        let wire = key & 7;
        let mut value = 0;
        let mut bytes = match wire {
            0 => {
                value = var(&mut input)?;
                &[][..]
            }
            1 => take(&mut input, 8)?,
            2 => {
                let n = usize::try_from(var(&mut input)?).map_err(|_| Reason::Size)?;
                take(&mut input, n)?
            }
            5 => take(&mut input, 4)?,
            _ => return Err(Reason::Malformed), // groups, including unknown groups
        };
        let Some(i) = desc.field.iter().position(|f| f.number() == tag) else {
            continue;
        };
        let field = &desc.field[i];
        if let Some(index) = field.oneof_index
            && std::mem::replace(&mut choices[index as usize], true)
        {
            return Err(Reason::Duplicate);
        }
        let strict = strict || (name == "Frame" && tag >= FIRST_STRICT);
        let word = |value: u64| match field.r#type() {
            _ if value > u32::MAX as u64 => Err(Reason::Malformed),
            Type::Enum if strict => known(field.type_name(), value),
            _ => Ok(()),
        };
        if field.label() == prost_types::field_descriptor_proto::Label::Repeated {
            let cap = list_limit(name, field.name())?;
            let full = if name == "Proposal" {
                Reason::ProposalTooLarge
            } else {
                Reason::Count
            };
            if matches!(field.r#type(), Type::Uint32 | Type::Enum) && wire == 2 {
                while !bytes.is_empty() {
                    word(var(&mut bytes)?)?;
                    counts[i] += 1;
                    if counts[i] > cap {
                        return Err(full);
                    }
                }
                continue;
            }
            counts[i] += 1;
            if counts[i] > cap {
                return Err(full);
            }
        } else if std::mem::replace(&mut counts[i], 1) != 0 {
            return Err(Reason::Duplicate);
        }
        match (field.r#type(), wire) {
            (Type::Message, 2) => inspect(
                schema,
                field.type_name().rsplit('.').next().unwrap(),
                bytes,
                depth - 1,
                strict,
            )?,
            (Type::String, 2) if strict && bytes.len() > MAX_TEXT => return Err(Reason::Size),
            (Type::Bytes, 2) if strict => byte_length(name, field.name(), bytes.len())?,
            (Type::Bytes | Type::String, 2) | (Type::Uint64 | Type::Sint64, 0) => {}
            (Type::Bool, 0) if value <= 1 => {}
            (Type::Uint32 | Type::Sint32 | Type::Enum, 0) => word(value)?,
            _ => return Err(Reason::Malformed),
        }
    }
    if strict {
        for (field, &count) in desc.field.iter().zip(&counts) {
            if count == 0
                && field.label() != prost_types::field_descriptor_proto::Label::Repeated
                && !may_miss(name, field.name())
            {
                return Err(Reason::Missing);
            }
        }
    }
    Ok(())
}
fn known(name: &str, value: u64) -> Result<(), Reason> {
    let name = name.rsplit('.').next().unwrap();
    let list = SCHEMA.enums.iter().find(|e| e.name() == name);
    if value != 0
        && list.is_some_and(|e| {
            e.value
                .iter()
                .any(|v| u64::try_from(v.number()) == Ok(value))
        })
    {
        return Ok(());
    }
    Err(Reason::UnknownEnum)
}
pub fn check(input: &[u8], depth: usize) -> Result<(), Reason> {
    inspect(&SCHEMA.messages, "Frame", input, depth, false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::MAX_DEPTH;
    #[test]
    fn reply_checks_lengths_before_buffering() {
        // Chunk with two data fields, a long name, or an unfinished word.
        for (input, why) in [
            (&[0xaa, 1, 6, 42, 1, 0, 42, 1][..], Reason::Duplicate),
            (&[0xaa, 1, 0x84, 32, 26, 0x81, 32], Reason::Size),
            (&[0xaa, 1, 1, 0x80], Reason::Malformed),
            (&[18, 0x80, 0x80, 0x80, 4], Reason::Malformed),
        ] {
            assert_eq!(ReplyBuffer::default().push(input), Err(why));
        }
    }

    #[test]
    fn reply_skips_extensions_and_accepts_reordered_fields() {
        use crate::{Codec, JOBS, MAX_BYTES};
        let codec = Codec::new(MAX_BYTES, MAX_DEPTH, &[JOBS]).unwrap();
        let mut bytes = vec![8, 1, 18, 16];
        bytes.extend([0; 16]);
        // Unknown fixed-width fields and a large extension inside Chunk.
        bytes.extend([0xa5, 6, 0, 0, 0, 0, 0xaa, 1]);
        let mut chunk = vec![42, 1, 7, 0xa2, 6, 0x80, 0x80, 0x40];
        chunk.resize(chunk.len() + MAX_PART_BYTES, 0);
        chunk.extend([32, 0, 26, 1, b'x', 16, 1, 8, 1]);
        prost::encoding::encode_varint(chunk.len() as u64, &mut bytes);
        bytes.extend(chunk);
        bytes.extend([0xa1, 6]);
        bytes.extend([0; 8]);
        let expected = codec.decode(&bytes).unwrap();
        assert_eq!(codec.decode_owned(bytes.clone()).unwrap(), expected);
        let mut reply = ReplyBuffer::default();
        for piece in bytes.chunks(3) {
            reply.push(piece).unwrap();
        }
        assert_eq!(reply.consumed(), bytes.len());
        assert!(reply.bytes.capacity() < MAX_TEXT);
        assert_eq!(reply.finish(&codec).unwrap(), expected);
    }

    #[test]
    fn schema_is_acyclic_and_every_list_has_a_budget() {
        fn height(name: &str, remaining: usize) -> usize {
            assert!(remaining > 0);
            let d = SCHEMA.messages.iter().find(|d| d.name() == name).unwrap();
            d.field
                .iter()
                .map(|f| {
                    if f.label() == prost_types::field_descriptor_proto::Label::Repeated {
                        list_limit(name, f.name()).unwrap();
                    }
                    if f.r#type() == Type::Message {
                        1 + height(f.type_name().rsplit('.').next().unwrap(), remaining - 1)
                    } else {
                        1
                    }
                })
                .max()
                .unwrap()
        }
        assert_eq!(height("Frame", MAX_DEPTH), 4);
    }
    #[test]
    fn levels_32_and_33() {
        // A synthetic schema exercises the same traversal beyond the v1 graph.
        let mut node = DescriptorProto {
            name: Some("Node".into()),
            ..Default::default()
        };
        node.field.push(prost_types::FieldDescriptorProto {
            number: Some(1),
            r#type: Some(Type::Message as i32),
            type_name: Some(".Node".into()),
            ..Default::default()
        });
        let schema = [node];
        let mut data = Vec::new();
        for _ in 1..32 {
            data = [vec![10, data.len() as u8], data].concat();
        }
        assert_eq!(inspect(&schema, "Node", &data, MAX_DEPTH, false), Ok(()));
        data = [vec![10, data.len() as u8], data].concat();
        assert_eq!(
            inspect(&schema, "Node", &data, MAX_DEPTH, false),
            Err(Reason::Depth)
        );
    }
}

#[test]
fn list_budgets_before_decode() {
    use crate::{ALL, Codec, MAX_BYTES, MAX_DEPTH};
    let codec = Codec::new(MAX_BYTES, MAX_DEPTH, ALL).unwrap();
    for payload in [
        [vec![26, 67, 10, 65], vec![1; 65]].concat(),
        [vec![26, 130, 1], [8, 1].repeat(65)].concat(),
        [vec![82, 130, 16], [10, 0].repeat(1025)].concat(),
    ] {
        let mut data = vec![8, 1, 18, 16, 1];
        data.resize(20, 0);
        data.extend(payload);
        assert_eq!(check(&data, MAX_DEPTH), Err(Reason::Count));
        assert_eq!(codec.decode(&data), Err(Reason::Count));
    }
}
