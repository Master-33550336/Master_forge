//! Local socket transport for the unprivileged client.
use hyper_util::rt::TokioIo;
use mf_types::RequestId;
use mf_wire::{
    ClientHello, Codec, Frame, MAX_DEPTH, Message, SUBMIT, VIEW, WATCH,
    service::{COMMANDS, Limits, SESSION, SOCKET, control_client::ControlClient, peer_allowed},
};
use std::{io, path::Path};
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
    tokio::time::timeout(limits.deadline(), handshake(directory, limits)).await?
}

async fn handshake(directory: &Path, limits: Limits) -> Result<Session, Error> {
    let uid = UnixStream::pair()?.0.peer_cred()?.uid();
    let socket = directory.join(SOCKET);
    // The authority is for HTTP/2 only. Every connection, including a
    // reconnect, goes through the credential-checked Unix connector.
    let channel = Endpoint::from_static("http://localhost")
        .buffer_size(limits.streams_per_client as usize)
        .connect_with_connector(service_fn(move |_| {
            let socket = socket.clone();
            async move {
                let stream = UnixStream::connect(socket).await?;
                if !peer_allowed(uid, stream.peer_cred().ok().map(|c| c.uid())) {
                    return Err(io::Error::new(
                        io::ErrorKind::PermissionDenied,
                        "Cannot verify the service account",
                    ));
                }
                Ok::<_, io::Error>(TokioIo::new(stream))
            }
        }))
        .await?;
    let max = limits.frame_bytes as usize;
    let mut client = ControlClient::new(channel)
        .max_decoding_message_size(max)
        .max_encoding_message_size(max);
    let request = RequestId::from_raw(1);
    let hello = ClientHello {
        offered: COMMANDS.iter().filter_map(|d| d.method.feature()).collect(),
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
    Ok(Session {
        client,
        nonce,
        features,
    })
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
        Message::GetView { .. } => (VIEW, RequestId::from_raw(2)),
        _ => return Err("Unsupported command. Check the client version".into()),
    };
    loop {
        let mut session = connect(directory).await?;
        if !session.features.contains(&feature) {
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
                    accept(frame)?;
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
}
