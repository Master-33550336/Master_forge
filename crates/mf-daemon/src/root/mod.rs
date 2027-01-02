//! The local service owns the listening socket and the lifetime of each session.
mod authority;
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "awaiting supervised effect dispatch")
)]
mod recipient;
mod socket;
mod watch;

pub use authority::Command;
use authority::{Peer, Project};
use mf_platform::broker::Error;

use mf_wire::{
    Codec, Frame, MAX_DEPTH, Message,
    service::{
        Limits, Method, NONCE_BYTES, SESSION,
        control_server::{Control, ControlServer},
        peer_allowed, registered_viewport,
    },
};
use std::{
    collections::BTreeMap,
    fs::File,
    future::poll_fn,
    io::{self, Read, Write},
    path::Path,
    pin::Pin,
    sync::{Arc, Mutex, OnceLock},
    task::Poll,
};
use tokio::signal::unix::{SignalKind, signal};
use tonic::{
    Request, Response, Status,
    metadata::{Binary, MetadataValue},
    transport::Server,
};

type Nonce = MetadataValue<Binary>;
struct Handshake {
    nonce: Nonce,
    peer: Peer,
    features: Vec<u32>,
}

struct Session {
    principal: u64,
    handshake: OnceLock<Handshake>,
    directory: OnceLock<mf_platform::directory::Directory>,
}

fn random<const N: usize>() -> io::Result<[u8; N]> {
    let mut bytes = [0; N];
    File::open("/dev/urandom")?.read_exact(&mut bytes)?;
    Ok(bytes)
}

impl Session {
    fn from_peer(account: u32, uid: Option<u32>) -> io::Result<Self> {
        let uid = uid
            .filter(|peer| peer_allowed(account, Some(*peer)))
            .ok_or(io::ErrorKind::PermissionDenied)?;
        // Injective local namespace for the verified Unix credential.
        let principal = (u64::from(u32::from_be_bytes(*b"uid:")) << 32) | u64::from(uid);
        Ok(Self {
            principal,
            handshake: OnceLock::new(),
            directory: OnceLock::new(),
        })
    }

    // JOIN: OpenFolder must compare the live identity with the request.
    // Attaching a descriptor alone grants no access.
    fn attach(&self, file: File) -> io::Result<()> {
        if !self
            .handshake
            .get()
            .is_some_and(|h| h.features.contains(&mf_wire::CONTRACTS))
        {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        let directory = mf_platform::directory::Directory::retain(file)?;
        self.directory.set(directory).map_err(|_| {
            io::Error::other("Directory already selected. Reconnect to select another.")
        })
    }

    fn start(&self, features: Vec<u32>) -> Result<Nonce, &'static str> {
        let failed = "Cannot create a session. Reconnect and try again.";
        let mut nonce = Nonce::from_bytes(&random::<NONCE_BYTES>().map_err(|_| failed)?);
        nonce.set_sensitive(true);
        // The audit trail gets a handshake ID, never the secret nonce.
        let peer = Peer {
            principal: self.principal,
            session: u64::from_ne_bytes(random().map_err(|_| failed)?),
        };
        self.handshake
            .set(Handshake {
                nonce: nonce.clone(),
                peer,
                features,
            })
            .map_err(|_| "Already negotiated. Open a fresh connection.")?;
        Ok(nonce)
    }

    fn check(&self, request: &Request<Frame>) -> Result<&Handshake, &'static str> {
        let mut values = request.metadata().get_all_bin(SESSION).iter();
        if let Some(handshake) = self.handshake.get()
            && values.next() == Some(&handshake.nonce)
            && values.next().is_none()
        {
            Ok(handshake)
        } else {
            Err("Invalid session. Reconnect and negotiate first.")
        }
    }
}

struct Service {
    codec: Codec,
    limits: Limits,
    clock: fn() -> Result<u64, Error>,
    projects: Mutex<BTreeMap<u64, Arc<Mutex<Project>>>>,
}

type Reply<'a, T = Frame> = Pin<Box<dyn Future<Output = Result<Response<T>, Status>> + Send + 'a>>;

fn status(error: Error) -> Status {
    match error {
        Error::NotFound => Status::not_found(error.to_string()),
        Error::Conflict => Status::aborted(error.to_string()),
        Error::CatalogFull(_) => Status::resource_exhausted(error.to_string()),
        Error::UnknownViewport
        | Error::PageTooSmall
        | Error::InvalidLicense
        | Error::OutputMismatch
        | Error::UnrestrictedQuarantine => Status::invalid_argument(error.to_string()),
        Error::MissingProject | Error::Unstaged | Error::ProjectMismatch => {
            Status::failed_precondition(error.to_string())
        }
        Error::RecoveryOnly | Error::Unavailable => Status::unavailable(error.to_string()),
    }
}

impl Service {
    fn new(
        limits: Limits,
        clock: fn() -> Result<u64, Error>,
        approved: impl IntoIterator<Item = Project>,
    ) -> io::Result<Self> {
        limits.validate().map_err(io::Error::other)?;
        let mut projects = BTreeMap::new();
        for project in approved {
            if projects
                .insert(project.id().raw(), Arc::new(Mutex::new(project)))
                .is_some()
            {
                return Err(io::Error::other(
                    "Duplicate project. Rebind or fork the copied folder.",
                ));
            }
        }
        let mut features = Vec::new();
        if !projects.is_empty() {
            features.extend(
                mf_wire::service::COMMANDS
                    .iter()
                    .filter_map(|d| d.method.feature()),
            );
            features.push(mf_wire::CONTRACTS);
        }
        let codec = Codec::new(limits.frame_bytes as usize, MAX_DEPTH, &features)
            .map_err(|_| io::Error::other("Check frame_bytes"))?;
        Ok(Self {
            limits,
            clock,
            codec,
            projects: Mutex::new(projects),
        })
    }
    fn dispatch<'a, T: Send + 'static>(
        &'a self,
        method: Method,
        request: Request<Frame>,
        handler: fn(&mut Command<'_>, Frame) -> Result<T, Error>,
    ) -> Reply<'a, T> {
        Box::pin(async move {
            let handshake = request
                .extensions()
                .get::<Arc<Session>>()
                .ok_or_else(|| Status::unauthenticated("Reconnect through the local socket."))?
                .check(&request)
                .map_err(Status::unauthenticated)?;
            let peer = handshake.peer;
            if !method
                .feature()
                .is_some_and(|f| handshake.features.contains(&f))
            {
                return Err(Status::unimplemented(
                    "This operation was not negotiated. Check available features.",
                ));
            }
            let frame = request.get_ref();
            let id = match (method, &frame.body) {
                (Method::Submit, Message::Submit(intent)) if intent.request == frame.request => {
                    intent.project
                }
                (Method::Watch, Message::Watch { project, .. }) => *project,
                (Method::GetView, Message::Canonical(bytes))
                    if handshake.features.contains(&mf_wire::CONTRACTS) =>
                {
                    let page = mf_types::records::PageRequest::decode(
                        bytes,
                        self.limits.frame_bytes as usize,
                        MAX_DEPTH - 1,
                    )
                    .map_err(|_| {
                        Status::invalid_argument(
                            "Invalid page request. Supply a versioned page and cursor.",
                        )
                    })?;
                    registered_viewport(page.viewport).map_err(Status::invalid_argument)?;
                    mf_types::ProjectId::from_raw(page.cursor.project)
                }
                (
                    Method::GetView,
                    Message::GetView {
                        project, viewport, ..
                    },
                ) => {
                    registered_viewport(*viewport).map_err(Status::invalid_argument)?;
                    *project
                }
                _ => {
                    return Err(Status::invalid_argument(
                        "Wrong command or request ID. Check the request.",
                    ));
                }
            };
            let project = self
                .projects
                .lock()
                .map_err(|_| status(Error::Unavailable))?
                .get(&id.raw())
                .cloned()
                .ok_or_else(|| status(Error::NotFound))?;
            let limits = self.limits;
            let clock = self.clock;
            let frame = request.into_inner();
            // Keep synchronous catalog work off the socket executor.
            tokio::task::spawn_blocking(move || {
                let mut project = project.lock().map_err(|_| Error::Unavailable)?;
                project.dispatch(peer, id, method, limits, clock, |command| {
                    if let Message::Submit(intent) = &frame.body {
                        command.bind(*intent)?;
                    }
                    handler(command, frame)
                })
            })
            .await
            .map_err(|_| status(Error::Unavailable))?
            .map(Response::new)
            .map_err(status)
        })
    }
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
            let mut features = self.codec.negotiate(hello).map_err(|_| {
                Status::failed_precondition(
                    "Required feature unavailable. Check the service version.",
                )
            })?;
            // Every Watch must be able to carry the snapshot required
            // when the catalog changes or the supplied cursor expires.
            if !features.contains(&mf_wire::CONTRACTS) {
                if hello.required.contains(&mf_wire::WATCH) {
                    return Err(Status::failed_precondition(
                        "Watch requires snapshot support. Offer contract records and reconnect.",
                    ));
                }
                features.retain(|feature| *feature != mf_wire::WATCH);
            }
            let session = request
                .extensions()
                .get::<Arc<Session>>()
                .ok_or_else(|| Status::unauthenticated("Reconnect through the local socket."))?;
            let nonce = session
                .start(features.clone())
                .map_err(Status::failed_precondition)?;
            let mut reply = Response::new(Frame {
                request: frame.request,
                body: Message::Features(features),
            });
            reply.metadata_mut().insert_bin(SESSION, nonce);
            Ok(reply)
        })
    }

    // JOIN: ComparisonRequest@1 supplies the object for comparison commands.
    fn submit<'s, 'a>(&'s self, request: Request<Frame>) -> Reply<'a>
    where
        's: 'a,
        Self: 'a,
    {
        self.dispatch(Method::Submit, request, |command, frame| {
            command.submit(frame)
        })
    }
    type WatchStream = watch::Events;
    fn watch<'s, 'a>(&'s self, request: Request<Frame>) -> Reply<'a, Self::WatchStream>
    where
        's: 'a,
        Self: 'a,
    {
        Box::pin(async move {
            let watch = self
                .dispatch(Method::Watch, request, |cmd, frame| cmd.watch(frame))
                .await?
                .into_inner();
            let project = self
                .projects
                .lock()
                .map_err(|_| status(Error::Unavailable))?
                .get(&watch.project())
                .cloned()
                .ok_or_else(|| status(Error::NotFound))?;
            Ok(Response::new(watch::Events::new(
                project, self.clock, watch,
            )))
        })
    }
    fn get_view<'s, 'a>(&'s self, request: Request<Frame>) -> Reply<'a>
    where
        's: 'a,
        Self: 'a,
    {
        self.dispatch(Method::GetView, request, |command, frame| {
            command.get_view(frame)
        })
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
    // An empty account has no project authority. Folder consent is the
    // only way to populate the project table.
    let service = ControlServer::new(Service::new(limits, authority::now_ms, [])?)
        .max_decoding_message_size(max)
        .max_encoding_message_size(max);
    let _account = socket::account_lock()?;
    let (_endpoint, incoming) = socket::listen(folder, limits).await?;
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
fn test_directory(name: &str) -> std::path::PathBuf {
    use std::os::unix::fs::DirBuilderExt;
    let parent = Path::new("../../target");
    std::fs::create_dir_all(parent).unwrap();
    let path = parent.join(format!("{name}-{}", std::process::id()));
    std::fs::DirBuilder::new()
        .mode(0o700)
        .create(&path)
        .unwrap();
    path
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn install_output_mismatch_is_invalid_argument() {
        let error = Error::OutputMismatch;
        let reply = status(error);
        assert_eq!(reply.code(), tonic::Code::InvalidArgument);
        assert_eq!(reply.message(), error.to_string());
    }

    #[test]
    fn install_unrestricted_quarantine_is_invalid_argument() {
        let error = Error::UnrestrictedQuarantine;
        let reply = status(error);
        assert_eq!(reply.code(), tonic::Code::InvalidArgument);
        assert_eq!(reply.message(), error.to_string());
    }

    #[test]
    fn one_directory_only_after_negotiation() {
        let dir = || File::open(".").unwrap();
        let peer = Session::from_peer(1, Some(1)).unwrap();
        assert!(peer.attach(dir()).is_err());
        peer.start(vec![]).unwrap();
        assert!(peer.attach(dir()).is_err());
        let peer = Session::from_peer(1, Some(1)).unwrap();
        peer.start(vec![mf_wire::CONTRACTS]).unwrap();
        assert!(peer.attach(File::open("Cargo.toml").unwrap()).is_err());
        peer.attach(dir()).unwrap();
        assert!(peer.attach(dir()).is_err());
        assert!(peer.directory.get().unwrap().identity().is_ok());
    }

    #[test]
    fn only_our_account_may_connect() {
        assert!(peer_allowed(501, Some(501)));
        assert!(!peer_allowed(501, Some(502)));
        assert!(!peer_allowed(501, None));
        assert!(Session::from_peer(501, Some(502)).is_err());
        assert!(Session::from_peer(501, None).is_err());
        let session = Session::from_peer(501, Some(501)).unwrap();
        assert_eq!(session.principal, u64::from_be_bytes(*b"uid:\0\0\x01\xf5"));
    }

    #[test]
    fn handshake_is_per_connection_and_once_only() {
        let session = Session::from_peer(501, Some(501)).unwrap();
        let fresh = Session::from_peer(501, Some(501)).unwrap();
        let mut before = Request::new(Frame {
            request: mf_types::RequestId::from_raw(1),
            body: Message::Features(vec![]),
        });
        assert!(session.check(&before).is_err());
        let token = session.start(vec![]).unwrap();
        assert!(session.start(vec![]).is_err());
        assert!(session.check(&before).is_err());
        before.metadata_mut().insert_bin(SESSION, token.clone());
        assert!(session.check(&before).is_ok());
        assert!(fresh.check(&before).is_err());
        fresh.start(vec![]).unwrap();
        assert_ne!(
            session.handshake.get().unwrap().peer.session,
            fresh.handshake.get().unwrap().peer.session
        );
        assert!(fresh.check(&before).is_err());
        before.metadata_mut().append_bin(SESSION, token);
        assert!(session.check(&before).is_err());
    }

    #[test]
    fn rpc_must_match_the_negotiated_method_and_registered_view() {
        use mf_types::{ProjectId, RequestId};
        use mf_wire::{VIEW, WATCH};
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        runtime.block_on(async {
            let service = Service {
                codec: Codec::new(mf_wire::MAX_BYTES, MAX_DEPTH, &[VIEW, WATCH]).unwrap(),
                limits: Limits::default(),
                clock: authority::now_ms,
                projects: Mutex::default(),
            };
            let session = Arc::new(Session::from_peer(501, Some(501)).unwrap());
            let token = session.start(vec![VIEW]).unwrap();
            let project = ProjectId::from_raw(2);
            let request = |body| {
                let mut req = Request::new(Frame {
                    request: RequestId::from_raw(5),
                    body,
                });
                req.extensions_mut().insert(session.clone());
                req.metadata_mut().insert_bin(SESSION, token.clone());
                req
            };
            let view = |viewport| {
                request(Message::GetView {
                    project,
                    viewport,
                    page: 0,
                })
            };
            let watch = || {
                request(Message::Watch {
                    project,
                    incarnation: 1,
                    after_seq: 0,
                })
            };
            assert_eq!(
                service.watch(watch()).await.unwrap_err().code(),
                tonic::Code::Unimplemented
            );
            assert_eq!(
                service.get_view(watch()).await.unwrap_err().code(),
                tonic::Code::InvalidArgument
            );
            assert!(
                service
                    .get_view(view(1))
                    .await
                    .unwrap_err()
                    .message()
                    .contains("unknown viewport")
            );
            assert_eq!(
                service.get_view(view(0)).await.unwrap_err().code(),
                tonic::Code::NotFound
            );
        });
    }

    #[test]
    fn negotiation_checks_feature_list_and_request_id() {
        use mf_wire::{ClientHello, SUBMIT};
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        runtime.block_on(async {
            let service = Service {
                limits: Limits::default(),
                clock: authority::now_ms,
                projects: Mutex::default(),
                codec: Codec::new(mf_wire::MAX_BYTES, MAX_DEPTH, &[]).unwrap(),
            };
            let id = mf_types::RequestId::from_raw(5);
            let session = Arc::new(Session::from_peer(501, Some(501)).unwrap());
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

    #[test]
    fn watch_needs_snapshot_support() {
        use mf_wire::{CONTRACTS, ClientHello, WATCH};
        let service = Service {
            limits: Limits::default(),
            clock: authority::now_ms,
            projects: Mutex::default(),
            codec: Codec::new(mf_wire::MAX_BYTES, MAX_DEPTH, &[WATCH, CONTRACTS]).unwrap(),
        };
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let negotiate = |offered, required| {
            let mut request = Request::new(Frame {
                request: mf_types::RequestId::from_raw(7),
                body: Message::Negotiate(ClientHello { offered, required }),
            });
            request
                .extensions_mut()
                .insert(Arc::new(Session::from_peer(501, Some(501)).unwrap()));
            runtime
                .block_on(service.negotiate(request))
                .map(|r| r.into_inner().body)
        };
        assert_eq!(
            negotiate(vec![WATCH], vec![]).unwrap(),
            Message::Features(vec![])
        );
        assert_eq!(
            negotiate(vec![WATCH], vec![WATCH]).unwrap_err().code(),
            tonic::Code::FailedPrecondition
        );
        assert_eq!(
            negotiate(vec![WATCH, CONTRACTS], vec![WATCH]).unwrap(),
            Message::Features(vec![WATCH, CONTRACTS])
        );
    }
}
