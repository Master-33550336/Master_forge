//! Local socket transport for the unprivileged client.
use hyper_util::rt::TokioIo;
use mf_types::RequestId;
use mf_wire::{
    ClientHello, Codec, Frame, MAX_DEPTH, Message, SUBMIT, VIEW, WATCH,
    service::{Limits, SESSION, SOCKET, control_client::ControlClient, peer_allowed},
};
use std::{io, path::Path};
use tokio::net::UnixStream;
use tonic::transport::Endpoint;
use tower::service_fn;

type Error = Box<dyn std::error::Error + Send + Sync>;

pub async fn negotiate(directory: &Path) -> Result<Vec<u32>, Error> {
    let limits = Limits::default();
    limits.validate()?;
    tokio::time::timeout(limits.deadline(), handshake(directory, limits)).await?
}

async fn handshake(directory: &Path, limits: Limits) -> Result<Vec<u32>, Error> {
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
        offered: vec![SUBMIT, WATCH, VIEW],
        required: vec![],
    };
    let reply = client
        .negotiate(Frame {
            request,
            body: Message::Negotiate(hello.clone()),
        })
        .await?;
    let mut values = reply.metadata().get_all_bin(SESSION).iter();
    let nonce = values.next().ok_or("Missing session nonce")?.to_bytes()?;
    if nonce.len() != mf_wire::service::NONCE_BYTES || values.next().is_some() {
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
    Ok(features)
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
}
