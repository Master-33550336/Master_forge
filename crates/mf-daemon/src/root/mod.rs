//! The local service owns the listening socket and the lifetime of each session.
mod socket;

use mf_wire::{
    Codec, Frame, MAX_DEPTH, Message,
    service::{
        Limits, NONCE_BYTES, SESSION,
        control_server::{Control, ControlServer},
    },
};
use std::{
    fs::File,
    future::poll_fn,
    io::{self, Read, Write},
    path::Path,
    pin::Pin,
    sync::{Arc, OnceLock},
    task::Poll,
};
use tokio::signal::unix::{SignalKind, signal};
use tonic::{
    Request, Response, Status,
    metadata::{Binary, MetadataValue},
    transport::Server,
};

type Nonce = MetadataValue<Binary>;
#[derive(Default)]
struct Session {
    nonce: OnceLock<Nonce>,
}

impl Session {
    fn start(&self) -> Result<Nonce, &'static str> {
        let mut random = [0; NONCE_BYTES];
        File::open("/dev/urandom")
            .and_then(|mut f| f.read_exact(&mut random))
            .map_err(|_| "Cannot create a session. Reconnect and try again.")?;
        let mut nonce = Nonce::from_bytes(&random);
        nonce.set_sensitive(true);
        self.nonce
            .set(nonce.clone())
            .map_err(|_| "Already negotiated. Open a fresh connection.")?;
        Ok(nonce)
    }

    fn check(&self, request: &Request<Frame>) -> Result<(), &'static str> {
        let mut values = request.metadata().get_all_bin(SESSION).iter();
        if let Some(nonce) = self.nonce.get()
            && values.next() == Some(nonce)
            && values.next().is_none()
        {
            Ok(())
        } else {
            Err("Invalid session. Reconnect and negotiate first.")
        }
    }
}

struct Service {
    codec: Codec,
}

type Reply<'a, T = Frame> = Pin<Box<dyn Future<Output = Result<Response<T>, Status>> + Send + 'a>>;

fn unavailable<'a, T>(request: Request<Frame>) -> Reply<'a, T> {
    Box::pin(async move {
        request
            .extensions()
            .get::<Arc<Session>>()
            .ok_or_else(|| Status::unauthenticated("Reconnect through the local socket."))?
            .check(&request)
            .map_err(Status::unauthenticated)?;
        Err(Status::unimplemented(
            "This operation was not negotiated. Check available features.",
        ))
    })
}

// Match the generated boxed futures without a procedural macro in the daemon.
impl Control for Service {
    fn negotiate<'s, 'a>(&'s self, request: Request<Frame>) -> Reply<'a>
    where
        's: 'a,
        Self: 'a,
    {
        Box::pin(async move {
            let frame = request.get_ref();
            let Message::Negotiate(hello) = &frame.body else {
                return Err(Status::invalid_argument(
                    "Send ClientHello before other commands.",
                ));
            };
            let features = self.codec.negotiate(hello).map_err(|_| {
                Status::failed_precondition(
                    "Required feature unavailable. Check the service version.",
                )
            })?;
            let session = request
                .extensions()
                .get::<Arc<Session>>()
                .ok_or_else(|| Status::unauthenticated("Reconnect through the local socket."))?;
            let nonce = session.start().map_err(Status::failed_precondition)?;
            let mut reply = Response::new(Frame {
                request: frame.request,
                body: Message::Features(features),
            });
            reply.metadata_mut().insert_bin(SESSION, nonce);
            Ok(reply)
        })
    }

    // JOIN: ComparisonRequest@1 supplies the object for comparison commands.
    // JOIN: decision 284 commit_intent. Keep Submit off until the writer
    // can authorize, commit and replay the receipt for this request.
    fn submit<'s, 'a>(&'s self, request: Request<Frame>) -> Reply<'a>
    where
        's: 'a,
        Self: 'a,
    {
        unavailable(request)
    }
    // JOIN: decision 286. Pull Broker::events one row at a time after
    // the last delivered sequence. Resync requires a fresh project view.
    type WatchStream = tokio_stream::Empty<Result<Frame, Status>>;
    fn watch<'s, 'a>(&'s self, request: Request<Frame>) -> Reply<'a, Self::WatchStream>
    where
        's: 'a,
        Self: 'a,
    {
        unavailable(request)
    }
    // JOIN: decision 286. Broker::view supplies the objects and watermark
    // from one authorized page, bounded by the negotiated frame budget.
    fn get_view<'s, 'a>(&'s self, request: Request<Frame>) -> Reply<'a>
    where
        's: 'a,
        Self: 'a,
    {
        unavailable(request)
    }
}

pub fn run(folder: &Path) -> io::Result<()> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(serve(folder, Limits::default()))
}

async fn serve(folder: &Path, limits: Limits) -> io::Result<()> {
    limits.validate().map_err(io::Error::other)?;
    let mut terminate = signal(SignalKind::terminate())?;
    let mut interrupt = signal(SignalKind::interrupt())?;
    let max = limits.frame_bytes as usize;
    let codec =
        Codec::new(max, MAX_DEPTH, &[]).map_err(|_| io::Error::other("Check frame_bytes"))?;
    let service = ControlServer::new(Service { codec })
        .max_decoding_message_size(max)
        .max_encoding_message_size(max);
    let _account = socket::account_lock()?;
    let (_endpoint, incoming) = socket::listen(folder, limits).await?;
    // JOIN: decision 284. Resolve retries through receipt_of after restart.
    // Work and reservations outlive this socket. Never clear them on start.
    let stop = poll_fn(move |cx| {
        if terminate.poll_recv(cx).is_ready() || interrupt.poll_recv(cx).is_ready() {
            Poll::Ready(())
        } else {
            Poll::Pending
        }
    });
    let server = Server::builder()
        .timeout(limits.deadline())
        .max_concurrent_streams(limits.streams_per_client)
        .concurrency_limit_per_connection(limits.streams_per_client as usize);
    writeln!(io::stdout(), "ready")?;
    server
        .serve_with_incoming_shutdown(service, incoming, stop)
        .await
        .map_err(io::Error::other)
}

#[cfg(test)]
mod tests {
    use super::*;
    use mf_wire::service::peer_allowed;

    #[test]
    fn only_our_account_may_connect() {
        assert!(peer_allowed(501, Some(501)));
        assert!(!peer_allowed(501, Some(502)));
        assert!(!peer_allowed(501, None));
    }

    #[test]
    fn handshake_is_per_connection_and_once_only() {
        let session = Session::default();
        let fresh = Session::default();
        let mut before = Request::new(Frame {
            request: mf_types::RequestId::from_raw(1),
            body: Message::Features(vec![]),
        });
        assert!(session.check(&before).is_err());
        let token = session.start().unwrap();
        assert!(session.start().is_err());
        assert!(session.check(&before).is_err());
        before.metadata_mut().insert_bin(SESSION, token.clone());
        assert!(session.check(&before).is_ok());
        assert!(fresh.check(&before).is_err());
        fresh.start().unwrap();
        assert!(fresh.check(&before).is_err());
        before.metadata_mut().append_bin(SESSION, token);
        assert!(session.check(&before).is_err());
    }

    #[test]
    fn negotiation_checks_feature_list_and_request_id() {
        use mf_wire::{ClientHello, SUBMIT};
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        runtime.block_on(async {
            let service = Service {
                codec: Codec::new(mf_wire::MAX_BYTES, MAX_DEPTH, &[]).unwrap(),
            };
            let id = mf_types::RequestId::from_raw(5);
            let session = Arc::new(Session::default());
            let request = |body| {
                let mut req = Request::new(Frame { request: id, body });
                req.extensions_mut().insert(session.clone());
                req
            };
            let hello = |required| {
                request(Message::Negotiate(ClientHello {
                    offered: vec![SUBMIT],
                    required,
                }))
            };
            let invalid = || request(Message::Features(vec![]));
            assert_eq!(
                service.submit(invalid()).await.unwrap_err().code(),
                tonic::Code::Unauthenticated
            );
            assert_eq!(
                service.get_view(invalid()).await.unwrap_err().code(),
                tonic::Code::Unauthenticated
            );
            assert!(service.watch(invalid()).await.is_err());
            assert!(service.negotiate(invalid()).await.is_err());
            assert!(service.negotiate(hello(vec![SUBMIT])).await.is_err());
            let reply = service.negotiate(hello(vec![])).await.unwrap();
            assert_eq!(reply.get_ref().request, id);
            assert_eq!(reply.get_ref().body, Message::Features(vec![]));
            assert!(service.negotiate(hello(vec![])).await.is_err());
            let mut next = invalid();
            next.metadata_mut()
                .insert_bin(SESSION, reply.metadata().get_bin(SESSION).unwrap().clone());
            assert_eq!(
                service.submit(next).await.unwrap_err().code(),
                tonic::Code::Unimplemented
            );
        });
    }
}
