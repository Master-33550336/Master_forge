//! Local socket transport for the unprivileged client.
mod directory;
use hyper_util::rt::TokioIo;
use mf_types::{
    RequestId,
    records::{BoundedPage, PageRequest, Record},
};
use mf_wire::{
    ClientHello, Codec, Frame, MAX_DEPTH, Message, SUBMIT, VIEW, WATCH,
    service::{COMMANDS, Limits, SESSION, SOCKET, control_client::ControlClient, peer_allowed},
};
use std::{
    io,
    path::Path,
    sync::{Arc, OnceLock},
};
use tokio::net::UnixStream;
use tonic::{
    Request,
    metadata::{Binary, MetadataValue},
    transport::{Channel, Endpoint},
};
use tower::service_fn;

type Error = Box<dyn std::error::Error + Send + Sync>;

struct Session {
    client: ControlClient<Channel>,
    nonce: MetadataValue<Binary>,
    features: Vec<u32>,
}

pub async fn negotiate(directory: &Path) -> Result<Vec<u32>, Error> {
    Ok(connect(directory).await?.features)
}

async fn connect(directory: &Path) -> Result<Session, Error> {
    let limits = Limits::default();
    limits.validate()?;
    tokio::time::timeout(limits.deadline(), handshake(directory, limits, None)).await?
}

async fn handshake(
    directory: &Path,
    limits: Limits,
    selected: Option<std::fs::File>,
) -> Result<Session, Error> {
    let uid = UnixStream::pair()?.0.peer_cred()?.uid();
    let socket = directory.join(SOCKET);
    // The authority is for HTTP/2 only. Every connection, including a
    // reconnect, goes through the credential-checked Unix connector.
    let handle = Arc::new(OnceLock::new());
    let mut connection = Some(handle.clone());
    let channel = Endpoint::from_static("http://localhost")
        .buffer_size(limits.streams_per_client as usize)
        .connect_with_connector(service_fn(move |_| {
            let socket = socket.clone();
            // A nonce and a directory may never migrate to a new socket.
            let pending = connection.take();
            async move {
                let directory = pending.ok_or(io::ErrorKind::NotConnected)?;
                let stream = UnixStream::connect(socket).await?;
                if !peer_allowed(uid, stream.peer_cred().ok().map(|c| c.uid())) {
                    return Err(io::Error::new(
                        io::ErrorKind::PermissionDenied,
                        "Cannot verify the service account",
                    ));
                }
                Ok::<_, io::Error>(TokioIo::new(directory::Stream {
                    socket: stream,
                    directory,
                    sent: false,
                }))
            }
        }))
        .await?;
    let max = limits.frame_bytes as usize;
    let mut client = ControlClient::new(channel)
        .max_decoding_message_size(max)
        .max_encoding_message_size(max);
    let request = RequestId::from_raw(1);
    let hello = ClientHello {
        offered: COMMANDS
            .iter()
            .filter_map(|d| d.method.feature())
            .chain([mf_wire::CONTRACTS])
            .collect(),
        required: vec![],
    };
    let reply = client
        .negotiate(Frame {
            request,
            body: Message::Negotiate(hello.clone()),
        })
        .await?;
    let mut values = reply.metadata().get_all_bin(SESSION).iter();
    let mut nonce = values.next().ok_or("Missing session nonce")?.clone();
    nonce.set_sensitive(true);
    if nonce.to_bytes()?.len() != mf_wire::service::NONCE_BYTES || values.next().is_some() {
        return Err("Invalid session nonce".into());
    }
    let frame = reply.into_inner();
    if frame.request != request {
        return Err("Response belongs to a different request".into());
    }
    let Message::Features(features) = frame.body else {
        return Err("Expected a feature reply".into());
    };
    Codec::new(max, MAX_DEPTH, &hello.offered)
        .and_then(|codec| codec.check_reply(&hello, &features))
        .map_err(|_| "Service returned unrequested features")?;
    // JOIN: OpenFolder and Rebind are the only calls with a selection.
    if let Some(file) = selected {
        if !features.contains(&mf_wire::CONTRACTS) {
            return Err("Folder access unavailable. Update the service.".into());
        }
        handle
            .set(file)
            .map_err(|_| "Select the directory on a new connection.")?;
    }
    Ok(Session {
        client,
        nonce,
        features,
    })
}

pub(crate) fn page_reply(bytes: &[u8]) -> Result<(BoundedPage, bool), Error> {
    let max = Limits::default().frame_bytes as usize;
    let (page, reset) = match Record::decode(bytes, max, MAX_DEPTH - 1)
        .map_err(|_| "Invalid view record. Reload the view")?
    {
        Record::BoundedPage(p) => (*p, false),
        Record::Resync(r)
            if r.resume == r.snapshot.request.cursor && r.snapshot.request.page == 0 =>
        {
            (r.snapshot, true)
        }
        _ => return Err("Invalid snapshot or cursor. Reload the view".into()),
    };
    let r = &page.request;
    if r.viewport != 0
        || r.max_items == 0
        || r.max_items > mf_wire::MAX_OBJECTS as u64
        || r.max_bytes > max as u64
        || page.watermark != r.cursor.after_seq
        || page.objects.len() as u64 > r.max_items
        || page.objects.windows(2).any(|w| w[0] >= w[1])
        || page
            .next
            .is_some_and(|n| Some(n) != r.page.checked_add(1) || page.objects.is_empty())
    {
        return Err("Invalid page limits, ordering or watermark. Reload the view".into());
    }
    let codec = Codec::new(r.max_bytes as usize, MAX_DEPTH, &[mf_wire::CONTRACTS])
        .map_err(|_| "Invalid page budget")?;
    codec
        .encode(Frame {
            request: RequestId::from_raw(2),
            body: Message::Canonical(bytes.to_vec()),
        })
        .map_err(|_| "Page exceeds its byte limit. Reload the view")?;
    Ok((page, reset))
}

fn verify(request: &mut Message, response: &Message) -> Result<(), Error> {
    match (request, response) {
        (_, Message::Failure { code, detail }) => {
            Err(format!("MF{}: {}", code.get(), detail.escape_debug()).into())
        }
        (Message::Submit(intent), Message::Receipt(record))
            if record.read().project() == intent.project
                && record.read().request() == intent.request
                && record.read().object() == intent.object =>
        {
            Ok(())
        }
        (Message::GetView { .. }, Message::Summary { .. }) => Ok(()),
        (Message::Canonical(query), Message::Canonical(bytes)) => {
            let q =
                PageRequest::decode(query, Limits::default().frame_bytes as usize, MAX_DEPTH - 1)
                    .map_err(|_| "Invalid page request")?;
            let (page, reset) = page_reply(bytes)?;
            let r = page.request;
            if q.cursor.project != r.cursor.project
                || q.viewport != r.viewport
                || r.max_bytes > q.max_bytes
                || r.max_items > q.max_items
                || (!reset && (q.cursor != r.cursor || q.page != r.page))
            {
                return Err("View reply does not match the request. Reload the view".into());
            }
            Ok(())
        }
        (Message::Watch { project, .. }, Message::Canonical(bytes)) => {
            let (page, reset) = page_reply(bytes)?;
            if !reset || page.request.cursor.project != project.raw() {
                return Err("Wrong watch snapshot. Reload the project view".into());
            }
            Ok(())
        }
        (
            Message::Watch {
                project,
                incarnation,
                after_seq,
            },
            Message::Event {
                project: p,
                incarnation: i,
                sequence,
                ..
            },
        ) if project == p && incarnation == i && after_seq.checked_add(1) == Some(*sequence) => {
            *after_seq = *sequence;
            Ok(())
        }
        _ => Err("Unexpected response or event sequence. Reload the project view".into()),
    }
}

// A local transport failure carries an error source. A peer's explicit
// refusal or a malformed frame must reach the caller unchanged.
fn disconnected(status: &tonic::Status) -> bool {
    use std::error::Error;
    use tonic::Code;
    status.source().is_some()
        && matches!(
            status.code(),
            Code::Cancelled | Code::Unknown | Code::Internal | Code::Unavailable
        )
}

pub(crate) async fn call(
    directory: &Path,
    mut body: Message,
    mut emit: impl FnMut(&Message) -> io::Result<()>,
) -> Result<(), Error> {
    let (feature, id) = match &body {
        Message::Submit(intent) => (SUBMIT, intent.request),
        Message::Watch { .. } => (WATCH, RequestId::from_raw(2)),
        Message::GetView { .. } | Message::Canonical(_) => (VIEW, RequestId::from_raw(2)),
        _ => return Err("Unsupported command. Check the client version".into()),
    };
    loop {
        let mut session = connect(directory).await?;
        let canonical = session.features.contains(&mf_wire::CONTRACTS);
        if !session.features.contains(&feature)
            || (matches!(body, Message::Canonical(_)) && !canonical)
        {
            return Err(
                "Command unavailable on this service. Check the negotiated features".into(),
            );
        }
        let timeout = Limits::default().deadline();
        let mut req = Request::new(Frame {
            request: id,
            body: body.clone(),
        });
        req.metadata_mut().insert_bin(SESSION, session.nonce);
        let mut accept = |frame: Frame| -> Result<(), Error> {
            if frame.request != id {
                return Err("Response belongs to a different request".into());
            }
            if !canonical && matches!(frame.body, Message::Canonical(_)) {
                return Err("Unnegotiated view record. Check the service version".into());
            }
            verify(&mut body, &frame.body)?;
            emit(&frame.body)?;
            Ok(())
        };
        let client = &mut session.client;
        if feature != WATCH {
            let reply = if feature == SUBMIT {
                tokio::time::timeout(timeout, client.submit(req)).await??
            } else {
                tokio::time::timeout(timeout, client.get_view(req)).await??
            };
            return accept(reply.into_inner());
        }
        let mut stream = tokio::time::timeout(timeout, client.watch(req))
            .await??
            .into_inner();
        // Resume only after delivering a verified event on this connection.
        // Each reconnect negotiates a new nonce and starts at that exact cursor.
        let mut delivered = false;
        loop {
            match tokio::time::timeout(timeout, stream.message()).await? {
                Ok(Some(frame)) => {
                    let reset = matches!(frame.body, Message::Canonical(_));
                    accept(frame)?;
                    if reset {
                        return Ok(());
                    }
                    delivered = true;
                }
                Ok(None) => return Ok(()),
                Err(status) if delivered && disconnected(&status) => break,
                Err(status) => return Err(status.into()),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_our_account_may_answer() {
        assert!(peer_allowed(501, Some(501)));
        assert!(!peer_allowed(501, Some(502)));
        assert!(!peer_allowed(501, None));
    }

    #[test]
    fn explicit_errors_are_not_disconnects() {
        for status in [
            tonic::Status::permission_denied("revoked"),
            tonic::Status::unavailable("recovery only"),
            tonic::Status::internal("bad frame"),
            tonic::Status::unknown("request failed"),
        ] {
            assert!(!disconnected(&status));
        }
        let lost = io::Error::from(io::ErrorKind::BrokenPipe);
        assert!(disconnected(&tonic::Status::from_error(Box::new(lost))));
    }

    #[test]
    fn resume_requires_the_exact_next_event() {
        use mf_types::ProjectId;
        let project = ProjectId::from_raw(7);
        let mut cursor = Message::Watch {
            project,
            incarnation: 3,
            after_seq: 5,
        };
        let event = |project, incarnation, sequence| Message::Event {
            project,
            incarnation,
            sequence,
            detail: "revision".into(),
        };
        for invalid in [
            event(project, 3, 5),
            event(project, 3, 7),
            event(project, 4, 6),
            event(ProjectId::from_raw(8), 3, 6),
        ] {
            assert!(verify(&mut cursor, &invalid).is_err());
        }
        verify(&mut cursor, &event(project, 3, 6)).unwrap();
        assert!(verify(&mut cursor, &event(project, 3, 6)).is_err());
        verify(&mut cursor, &event(project, 3, 7)).unwrap();
        assert!(matches!(cursor, Message::Watch { after_seq: 7, .. }));
        assert!(verify(&mut cursor, &Message::Features(vec![])).is_err());
    }
    #[test]
    fn snapshots_are_bound_to_the_watch_and_page_budget() {
        use mf_types::{
            ProjectId,
            records::{BoundedPage, PageRequest, Resync, ViewCursor},
        };
        let cursor = ViewCursor {
            project: 7,
            incarnation: 4,
            after_seq: 8,
        };
        let query = PageRequest {
            cursor: cursor.clone(),
            viewport: 0,
            page: 0,
            max_items: 1,
            max_bytes: 4096,
        };
        let page = BoundedPage {
            request: query.clone(),
            objects: vec![[9; 32]],
            watermark: 8,
            next: Some(1),
        };
        let response = |p: &BoundedPage| Message::Canonical(p.encode(4096, 32).unwrap());
        let mut request = Message::Canonical(query.encode(4096, 32).unwrap());
        verify(&mut request, &response(&page)).unwrap();
        for edited in 0..7 {
            let mut bad = page.clone();
            match edited {
                0 => bad.request.cursor.project += 1,
                1 => bad.request.cursor.incarnation += 1,
                2 => bad.watermark += 1,
                3 => bad.objects.push([10; 32]),
                4 => bad.next = Some(3),
                5 => bad.request.max_bytes = 1,
                _ => bad.request.max_items += 1,
            }
            assert!(verify(&mut request, &response(&bad)).is_err());
        }
        let mut watch = Message::Watch {
            project: ProjectId::from_raw(7),
            incarnation: 3,
            after_seq: 5,
        };
        let reset = |snapshot: BoundedPage, resume: ViewCursor| {
            Message::Canonical(Resync { snapshot, resume }.encode(4096, 32).unwrap())
        };
        assert!(verify(&mut watch, &response(&page)).is_err());
        verify(&mut watch, &reset(page.clone(), cursor.clone())).unwrap();
        let mut other = page.clone();
        other.request.cursor.project += 1;
        assert!(verify(&mut watch, &reset(other.clone(), cursor)).is_err());
        assert!(verify(&mut watch, &reset(other.clone(), other.request.cursor)).is_err());
    }
}
