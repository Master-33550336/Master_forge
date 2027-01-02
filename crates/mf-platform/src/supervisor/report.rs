use mf_types::{ObjectId, ObjectIdHasher, ObjectType, RequestId};
use mf_wire::{
    Codec, Frame, Message,
    record::{
        Call, CallKind, Capture, Certainty, ExecReport, Fact, FactKind, NamedObject, Outcome,
    },
};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::File,
    io::{self, Read, Seek, Write},
    path::{Path, PathBuf},
};

pub(super) fn codec() -> Codec {
    Codec::new(mf_wire::MAX_BYTES, mf_wire::MAX_DEPTH, &[mf_wire::JOBS]).expect("contract bounds")
}

/// JOIN: no observation authorizes a release. Each source reports its own fact.
#[derive(Clone, Debug, PartialEq)]
pub struct Facts {
    pub tree: Fact,
    pub mount: Fact,
    pub device: Fact,
    pub bill: Fact,
    conflicts: BTreeSet<FactKind>,
}
impl Facts {
    pub fn new(attempt: u64, epoch: u64, now: u64) -> Self {
        let unknown = |kind: FactKind, n| Fact {
            attempt: Some(attempt),
            epoch: Some(epoch),
            sequence: Some(n),
            kind: Some(kind as i32),
            certainty: Some(Certainty::Unknown as i32),
            at_ms: Some(now),
            ..Default::default()
        };
        Self {
            tree: unknown(FactKind::TreeGone, 1),
            mount: unknown(FactKind::MountReleased, 2),
            device: unknown(FactKind::DeviceQuiet, 3),
            bill: unknown(FactKind::BillFinal, 4),
            conflicts: BTreeSet::new(),
        }
    }
    pub fn record(&mut self, f: Fact) -> io::Result<()> {
        let bad = io::ErrorKind::InvalidData;
        codec()
            .encode(Frame {
                request: RequestId::from_raw(0),
                body: Message::Fact(f.clone()),
            })
            .map_err(io::Error::other)?;
        let slot = match f.kind() {
            FactKind::TreeGone => &mut self.tree,
            FactKind::MountReleased => &mut self.mount,
            FactKind::DeviceQuiet => &mut self.device,
            FactKind::BillFinal => &mut self.bill,
            _ => return Err(bad.into()),
        };
        if f.attempt != slot.attempt || f.epoch != slot.epoch || self.conflicts.contains(&f.kind())
        {
            return Err(bad.into());
        }
        if slot.certainty() != Certainty::Unknown && *slot != f {
            self.conflicts.insert(f.kind());
            slot.certainty = Some(Certainty::Unknown as i32);
            slot.used.clear();
            return Err(bad.into());
        }
        *slot = f;
        Ok(())
    }
}
/// The last case, summed up from its captures. A report may only repeat this
/// sum, once. It is no second measurement.
struct Case {
    case: u64,
    repeats: u32,
    nonfinite: Option<u64>,
    refused: bool,
    reported: bool,
}
impl Case {
    fn add(last: &mut Option<Self>, c: &Capture) {
        if last.as_ref().is_none_or(|l| l.case != c.case()) {
            *last = Some(Self {
                case: c.case(),
                repeats: 0,
                nonfinite: Some(0),
                refused: false,
                reported: false,
            });
        }
        let Some(l) = last else { return };
        l.repeats += 1;
        l.nonfinite = l.nonfinite.and_then(|n| n.checked_add(c.nonfinite()));
        l.refused |= c.refusal.is_some();
    }
    fn agrees(last: &mut Option<Self>, r: &ExecReport) -> bool {
        last.as_mut().is_some_and(|l| {
            !std::mem::replace(&mut l.reported, true)
                && l.case == r.case()
                && l.repeats == r.repeats()
                && l.nonfinite == Some(r.nonfinite())
                && l.refused == r.p95_ns.is_none()
        })
    }
}
/// The object header includes the length. For worker outputs only Final
/// supplies it, so hash the file incrementally once the last chunk is in.
pub(super) fn blob_id(file: &mut File) -> io::Result<ObjectId> {
    file.rewind()?;
    let mut hasher = ObjectIdHasher::new(ObjectType::BLOB, file.metadata()?.len());
    let mut buf = [0; 8192];
    loop {
        let n = mf_os::retry_interrupted(|| file.read(&mut buf))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    hasher.finish().map_err(io::Error::other)
}

struct Stage {
    file: File,
    length: u64,
    verified: Option<ObjectId>,
}
impl Stage {
    fn new(dir: Option<&Path>) -> io::Result<Self> {
        // Never use an output name as a path. Remove the directory entry
        // before writing even one byte. Only this process holds the file.
        #[cfg(unix)]
        let name = crate::store::upload_uuid().map_err(io::Error::other)?;
        #[cfg(not(unix))]
        let name = {
            use std::hash::{BuildHasher, RandomState};
            let id = RandomState::new().hash_one(std::process::id());
            format!("mf-output-{id:016x}")
        };
        let path = dir
            .map_or_else(std::env::temp_dir, Path::to_owned)
            .join(name);
        let mut options = File::options();
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o000);
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            options.share_mode(4); // FILE_SHARE_DELETE only, for remove_file below.
        }
        let file = options
            .read(true)
            .write(true)
            .create_new(true)
            .open(&path)?;
        std::fs::remove_file(path)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            if file.metadata()?.nlink() != 0 {
                return Err(io::ErrorKind::PermissionDenied.into());
            }
        }
        Ok(Self {
            file,
            length: 0,
            verified: None,
        })
    }
}

/// Only non-chunk replies and chunk coordinates survive the worker stream.
#[derive(Default)]
pub struct Output {
    replies: Vec<u8>,
    chunks: Vec<(String, u64, u64)>,
    pending: Vec<u8>,
    reply: mf_wire::ReplyBuffer,
    discard: usize,
    directory: Option<PathBuf>,
    files: BTreeMap<String, Stage>,
    refusal: Option<(String, &'static str)>,
    attempt: Option<u64>,
    sequence: u64,
    complete: bool,
    fenced: bool,
    #[cfg(test)]
    peak_frame: usize,
}
impl std::fmt::Debug for Output {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Output")
            .field("attempt", &self.attempt)
            .field("sequence", &self.sequence)
            .field("chunks", &self.chunks)
            .field("refusal", &self.refusal)
            .field("complete", &self.complete)
            .field("fenced", &self.fenced)
            .finish()
    }
}
impl Output {
    #[cfg(target_os = "macos")]
    pub(super) fn for_job(attempt: u64, directory: &Path) -> Self {
        Self {
            attempt: Some(attempt),
            directory: Some(directory.to_owned()),
            ..Self::default()
        }
    }

    /// Read only to the next length or frame boundary.
    pub(super) fn remaining(&self) -> usize {
        if self.discard > 0 {
            self.discard
        } else if self.pending.len() < 4 {
            4 - self.pending.len()
        } else {
            let len = u32::from_le_bytes(self.pending[..4].try_into().unwrap()) as usize;
            len - self.reply.consumed()
        }
    }
    /// Accept arbitrary socket splits, including splits inside the length.
    pub fn append(&mut self, mut data: &[u8]) {
        let codec = codec();
        while !data.is_empty() {
            if self.complete {
                self.fence();
            }
            let n = self.remaining().min(data.len());
            let (part, rest) = data.split_at(n);
            data = rest;
            if self.discard > 0 {
                self.discard -= n;
                continue;
            }
            if self.pending.len() < 4 {
                self.pending.extend_from_slice(part);
                if self.pending.len() == 4 {
                    let len = self.remaining();
                    if len == 0 || codec.check_length(len).is_err() {
                        // An invalid length gives no count of bytes to drain.
                        self.pending.clear();
                        self.fence();
                    }
                }
                continue;
            }
            let left = self.remaining() - n;
            if self.reply.push(part).is_err() {
                self.fence();
                self.discard = left;
                continue;
            }
            #[cfg(test)]
            {
                self.peak_frame = self.peak_frame.max(4 + self.reply.consumed());
            }
            if left == 0 {
                self.pending.clear();
                match std::mem::take(&mut self.reply).finish(&codec) {
                    Ok(frame) => self.record(frame, &codec),
                    Err(_) => self.fence(),
                }
            }
        }
    }
    fn record(&mut self, frame: Frame, codec: &Codec) {
        let (attempt, seq) = match &frame.body {
            Message::Heartbeat(h) => (h.attempt(), h.sequence()),
            Message::Capture(c) => (c.attempt(), c.sequence()),
            Message::Chunk(c) => (c.attempt(), c.sequence()),
            Message::Final(f) => (f.attempt(), f.sequence()),
            _ => return self.fence(),
        };
        self.sequence += 1;
        if *self.attempt.get_or_insert(attempt) != attempt || seq != self.sequence {
            self.fence();
        }
        if let Message::Chunk(c) = frame.body {
            self.chunks
                .push((c.name().to_owned(), c.offset(), c.data().len() as u64));
            if !self.fenced {
                let Ok(stage) = self.stage(c.name()) else {
                    return self.refuse(c.name(), "Cannot stage output. Check the private volume.");
                };
                if c.offset() != stage.length {
                    return self
                        .refuse(c.name(), "Unexpected chunk offset. Send contiguous chunks.");
                }
                if stage.file.write_all(c.data()).is_err() {
                    return self.refuse(c.name(), "Cannot write output. Check the private volume.");
                }
                stage.length += c.data().len() as u64;
            }
            return;
        }
        if let Message::Final(f) = &frame.body
            && !self.fenced
        {
            if f.outcome() == Outcome::Complete {
                self.verify(&f.outputs);
            } else {
                self.fence();
            }
        }
        // Re-encode known fields only. Never keep opaque wire extensions.
        if codec.send(&mut self.replies, frame).is_err() {
            self.fence();
        }
    }
    fn stage(&mut self, name: &str) -> io::Result<&mut Stage> {
        if !self.files.contains_key(name) {
            if self.files.len() >= mf_wire::MAX_OBJECTS {
                return Err(io::ErrorKind::InvalidData.into());
            }
            self.files
                .insert(name.to_owned(), Stage::new(self.directory.as_deref())?);
        }
        Ok(self.files.get_mut(name).unwrap())
    }
    fn verify(&mut self, outputs: &[NamedObject]) {
        for item in outputs {
            let name = item.name();
            // Empty blobs are sent without any Chunk.
            if item.length() != 0 && !self.files.contains_key(name) {
                return self.refuse(name, "Missing output. Send all declared chunks.");
            }
            let Ok(stage) = self.stage(name) else {
                return self.refuse(name, "Cannot stage output. Check the private volume.");
            };
            if item.length() != stage.length
                || stage.file.metadata().map(|m| m.len()).ok() != Some(stage.length)
            {
                return self.refuse(name, "Wrong output length. Check the declaration.");
            }
            let Ok(id) = blob_id(&mut stage.file) else {
                return self.refuse(name, "Cannot verify output. Check the private volume.");
            };
            if item.object() != id.as_bytes() {
                return self.refuse(name, "Wrong output ID. Check the declaration.");
            }
            stage.verified = Some(id);
        }
        if let Some((name, _)) = self.files.iter().find(|(_, s)| s.verified.is_none()) {
            return self.refuse(
                &name.clone(),
                "Unknown output. Declare each output in Final.",
            );
        }
        self.complete = true;
    }
    fn refuse(&mut self, name: &str, reason: &'static str) {
        self.refusal = Some((name.to_owned(), reason));
        self.fence();
    }
    pub fn refusal(&self) -> Option<(&str, &'static str)> {
        self.refusal
            .as_ref()
            .map(|(name, why)| (name.as_str(), *why))
    }
    /// The verified pre-install stream. The caller cannot write the backing.
    pub fn staged(&mut self, name: &str) -> io::Result<(ObjectId, impl Read + '_)> {
        let denied = io::ErrorKind::PermissionDenied;
        if !self.attempt.is_some_and(|a| self.accepted(a)) {
            return Err(denied.into());
        }
        let stage = self.files.get_mut(name).ok_or(io::ErrorKind::NotFound)?;
        stage.file.rewind()?;
        Ok((
            stage.verified.ok_or(denied)?,
            Read::by_ref(&mut stage.file).take(stage.length),
        ))
    }
    /// Framed non-chunk replies, including a stop acknowledgement.
    pub fn raw(&self) -> &[u8] {
        &self.replies
    }
    #[cfg(target_os = "macos")]
    pub(super) fn end(&mut self) {
        if !self.complete || !self.pending.is_empty() {
            self.fence();
        }
        self.pending.clear();
        self.discard = 0;
        self.directory = None;
    }
    pub fn fence(&mut self) {
        self.complete = false;
        self.fenced = true;
        self.files.clear();
        // Release the part at once. Drain its tail without reading it as a
        // length. A split length alone still belongs to the current frame.
        if self.pending.len() == 4 {
            self.discard = self.remaining();
            self.pending.clear();
            self.reply = mf_wire::ReplyBuffer::default();
        }
    }
    pub fn accepted(&self, attempt: u64) -> bool {
        self.check(attempt, None)
    }
    pub fn matches_calls(&self, attempt: u64, calls: &[Call]) -> bool {
        self.check(attempt, Some(calls))
    }
    fn check(&self, attempt: u64, calls: Option<&[Call]>) -> bool {
        // A report occupies its own place among run replies. Expand repeats lazily.
        let mut replies = Vec::new();
        let mut design = None;
        let mut case = 0;
        for (i, call) in calls.unwrap_or_default().iter().enumerate() {
            if call.attempt != Some(attempt) || call.sequence != Some(i as u64 + 1) {
                return false;
            }
            match call.kind() {
                CallKind::Load if design.is_none() => design = call.artifact.as_deref(),
                CallKind::Unload => design = None,
                CallKind::Run if call.repeats() > 0 => {
                    let (Some(id), Some(seed)) = (design, call.seed) else {
                        return false;
                    };
                    replies.push((Some((case, id, seed)), call.repeats()));
                    case += 1;
                }
                CallKind::Report => replies.push((None, 1)),
                _ => return false,
            }
        }
        let mut expected = replies.into_iter().flat_map(|(run, n)| {
            (0..n).map(move |repeat| run.map(|(case, id, seed)| (case, repeat, id, seed)))
        });
        if self.fenced || !self.complete || self.attempt != Some(attempt) {
            return false;
        }
        let codec = codec();
        let mut stream = self.raw();
        let mut last = None;
        while let Ok(Some(frame)) = codec.receive(&mut stream) {
            match frame.body {
                Message::Heartbeat(h) => {
                    if calls.is_some() && expected.next() != Some(None)
                        || h.report.is_some_and(|r| !Case::agrees(&mut last, &r))
                    {
                        return false;
                    }
                }
                Message::Capture(c) => {
                    if matches!(
                        c.refusal.as_deref(),
                        Some("WrongArithmetic" | "ZeroRepeats" | "NotLoaded" | "AlreadyLoaded")
                    ) || !c.outputs.iter().all(|v| {
                        v.name()
                            .strip_prefix("out.")
                            .and_then(|s| s.parse::<usize>().ok())
                            .is_some_and(|i| i < c.outputs.len() && v.name() == format!("out.{i}"))
                    }) || !c.state.iter().all(|v| {
                        v.name()
                            .strip_prefix("state.")
                            .is_some_and(|s| !s.is_empty())
                    }) || (calls.is_some()
                        && expected.next()
                            != Some(Some((c.case(), c.repeat(), c.design(), c.seed()))))
                    {
                        return false;
                    }
                    Case::add(&mut last, &c);
                }
                Message::Final(_) => return stream.is_empty() && expected.next().is_none(),
                _ => return false,
            }
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mf_wire::record::{Chunk, Final};

    fn packet(body: Message) -> Vec<u8> {
        let mut frame = vec![];
        codec()
            .send(
                &mut frame,
                Frame {
                    request: RequestId::from_raw(1),
                    body,
                },
            )
            .unwrap();
        frame
    }
    fn send(out: &mut Output, body: Message) -> usize {
        let frame = packet(body);
        for part in frame.chunks(37) {
            out.append(part);
        }
        frame.len()
    }
    fn chunk(seq: u64, offset: u64, bytes: &[u8]) -> Message {
        Message::Chunk(Chunk {
            attempt: Some(1),
            sequence: Some(seq),
            name: Some("result".into()),
            offset: Some(offset),
            data: Some(bytes.to_vec()),
        })
    }
    fn declared(bytes: &[u8]) -> NamedObject {
        NamedObject {
            name: Some("result".into()),
            length: Some(bytes.len() as u64),
            object: Some(ObjectType::BLOB.id_of(bytes).as_bytes().to_vec()),
        }
    }
    fn complete(seq: u64, outputs: Vec<NamedObject>) -> Message {
        Message::Final(Final {
            attempt: Some(1),
            sequence: Some(seq),
            outcome: Some(Outcome::Complete as i32),
            outputs,
            reason: None,
        })
    }

    #[test]
    fn staged_file_stays_private_until_close() {
        let dir = std::env::temp_dir().join(format!("mf-stage-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let mut stage = Stage::new(Some(&dir)).unwrap();
        stage.file.write_all(b"result").unwrap();
        // Windows can keep a directory entry until the last handle closes.
        for entry in std::fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            assert!(File::open(&path).is_err());
            assert!(File::options().write(true).open(&path).is_err());
        }
        assert_eq!(
            blob_id(&mut stage.file).unwrap(),
            ObjectType::BLOB.id_of(b"result")
        );
        drop(stage);
        std::fs::remove_dir(dir).unwrap();
    }

    fn refusal(fault: &str) {
        let mut out = Output::default();
        send(&mut out, chunk(1, 0, b"first"));
        let mut item = declared(b"firstsecond");
        let mut outputs = vec![];
        let mut offset = 5;
        match fault {
            "hash" => item.object = declared(b"different").object,
            "length" => item.length = Some(8),
            "gap" => offset += 1,
            "overlap" => offset -= 1,
            "missing" => outputs.push(NamedObject {
                name: Some("absent".into()),
                ..declared(b"x")
            }),
            _ => {}
        }
        if fault != "unknown" {
            outputs.push(item);
        }
        send(&mut out, chunk(2, offset, b"second"));
        send(&mut out, complete(3, outputs));
        assert!(!out.accepted(1), "{fault}");
        let name = if fault == "missing" {
            "absent"
        } else {
            "result"
        };
        let (rejected, reason) = out.refusal().unwrap();
        assert_eq!(rejected, name);
        let expected = match fault {
            "hash" => "Wrong output ID",
            "length" => "Wrong output length",
            "gap" | "overlap" => "Unexpected chunk offset",
            "unknown" => "Unknown output",
            "missing" => "Missing output",
            _ => unreachable!(),
        };
        assert!(reason.starts_with(expected));
        assert!(out.files.is_empty());
        assert!(out.staged("result").is_err());
        assert!(!out.raw().windows(5).any(|w| w == b"first"), "{fault}");
    }
    #[test]
    fn staged_hash() {
        refusal("hash");
    }
    #[test]
    fn staged_length() {
        refusal("length");
    }
    #[test]
    fn staged_gap() {
        refusal("gap");
    }
    #[test]
    fn staged_overlap() {
        refusal("overlap");
    }
    #[test]
    fn staged_unknown() {
        refusal("unknown");
    }
    #[test]
    fn staged_missing() {
        refusal("missing");
    }
    #[test]
    fn staged_bad_length_cannot_hide_a_later_reply() {
        let mut out = Output::default();
        let stopped = packet(Message::Final(Final {
            attempt: Some(1),
            sequence: Some(1),
            outcome: Some(Outcome::Stopped as i32),
            reason: Some("stopped".into()),
            outputs: vec![],
        }));
        let banner = b"\nrunning 1 test\n";
        for word in banner.chunks(4) {
            out.append(word);
        }
        assert!(out.fenced);
        out.append(&stopped);
        assert_eq!(out.raw(), stopped);
        assert!(!out.accepted(1));

        for prefix in [banner.as_slice(), &[0; 4], &u32::MAX.to_le_bytes()] {
            let stream = [prefix, &stopped].concat();
            for size in 1..=stream.len() {
                let mut combined = Output::default();
                for part in stream.chunks(size) {
                    combined.append(part);
                }
                assert_eq!(combined.raw(), out.raw(), "read size {size}");
                assert!(combined.fenced);
                assert!(!combined.accepted(1));
            }
        }
    }

    #[test]
    fn staged_stop_keeps_the_next_reply() {
        let part = packet(chunk(2, 1, &vec![7; 65536]));
        let stopped = packet(Message::Final(Final {
            attempt: Some(1),
            sequence: Some(3),
            outcome: Some(Outcome::Stopped as i32),
            reason: Some("stopped".into()),
            outputs: vec![],
        }));
        for cut in [part.len() - 1, 1, 2, 3, 4, 4096, 32768, 65536, part.len()] {
            let mut out = Output::default();
            send(&mut out, chunk(1, 0, b"x"));
            out.append(&part[..cut]);
            assert_eq!(out.files.len(), 1);
            out.fence();
            assert!(out.files.is_empty());
            assert!(out.pending.len() < 4);
            for piece in part[cut..].chunks(4).chain(stopped.chunks(4)) {
                out.append(piece);
            }
            assert_eq!(out.raw(), stopped, "cut at {cut}");
            assert!(out.files.is_empty());
            assert!(!out.accepted(1));
        }
    }

    #[test]
    fn staged_oversize_refused_at_length() {
        // Frame.chunk, then Chunk.data first, with no payload yet.
        for (size, length) in [
            (mf_wire::MAX_PART_BYTES + 1, &[0x81, 0x80, 0x40][..]),
            (8 * mf_wire::MAX_PART_BYTES, &[0x80, 0x80, 0x80, 4]),
        ] {
            let mut out = Output::default();
            send(&mut out, chunk(1, 0, b"x"));
            let mut body_length = length.to_vec();
            body_length[0] += 1 + length.len() as u8;
            let len = size + 3 + 2 * length.len();
            out.append(&(len as u32).to_le_bytes());
            out.append(&[0xaa, 1]);
            out.append(&body_length);
            out.append(&[42]);
            for byte in length {
                assert!(!out.fenced);
                out.append(&[*byte]);
            }
            assert!(out.fenced);
            assert!(out.files.is_empty());
            assert!(out.pending.is_empty());
        }
    }

    #[test]
    fn staged_many_chunks() {
        let mut out = Output::default();
        let part = [7u8; 16384];
        let mut max = 0;
        for i in 0..256 {
            let n = send(&mut out, chunk(i + 1, i * part.len() as u64, &part));
            max = max.max(n);
            assert!(out.raw().is_empty());
            assert!(out.pending.is_empty());
        }
        send(&mut out, complete(257, vec![declared(&part.repeat(256))]));
        assert!(out.accepted(1));
        assert_eq!(out.peak_frame, max);
        assert_eq!(out.chunks.len(), 256);
        assert_eq!(out.chunks[255], ("result".into(), 255 * 16384, 16384));
    }
    #[test]
    fn staged_interleaved_and_empty() {
        let mut out = Output::default();
        send(&mut out, chunk(1, 0, b"a"));
        let Message::Chunk(mut other) = chunk(2, 0, b"second result") else {
            unreachable!()
        };
        other.name = Some("../other".into());
        let mut second = declared(other.data());
        second.name.clone_from(&other.name);
        send(&mut out, Message::Chunk(other));
        send(&mut out, chunk(3, 1, b"b"));
        let empty = NamedObject {
            name: Some("empty".into()),
            ..declared(b"")
        };
        send(&mut out, complete(4, vec![empty, second, declared(b"ab")]));
        assert!(out.matches_calls(1, &[]));
        assert!(!out.accepted(2));
        assert!(!out.raw().windows(6).any(|w| w == b"second"));
        for (name, bytes) in [
            ("result", b"ab".as_slice()),
            ("../other", b"second result"),
            ("empty", b""),
        ] {
            let (id, mut stream) = out.staged(name).unwrap();
            assert_eq!(id, ObjectType::BLOB.id_of(bytes));
            let mut actual = vec![];
            stream.read_to_end(&mut actual).unwrap();
            assert_eq!(actual, bytes);
        }
        out.append(&[0]);
        assert!(out.files.is_empty());
        assert!(!out.accepted(1));
    }

    #[test]
    fn staged_counters_and_stop() {
        for (attempt, sequence) in [(2, 2), (1, 1), (1, 3), (1, 2)] {
            let mut out = Output::default();
            send(&mut out, chunk(1, 0, b"a"));
            let Message::Chunk(mut next) = chunk(sequence, 1, b"private") else {
                unreachable!()
            };
            next.attempt = Some(attempt);
            send(&mut out, Message::Chunk(next));
            if (attempt, sequence) == (1, 2) {
                out.fence();
            }
            send(&mut out, complete(3, vec![declared(b"aprivate")]));
            assert!(!out.accepted(1));
            assert!(out.files.is_empty());
            assert!(!out.raw().windows(7).any(|w| w == b"private"));
        }
    }
}
