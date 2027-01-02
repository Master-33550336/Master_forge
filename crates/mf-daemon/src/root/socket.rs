//! Attach one session to one OS-checked connection, independent of HTTP/2 streams.
use super::Session;
use mf_wire::service::{Limits, SOCKET};
use std::{
    fs, io,
    os::unix::fs::{FileTypeExt, MetadataExt, PermissionsExt},
    path::{Path, PathBuf},
    pin::Pin,
    sync::Arc,
    task::{Context, Poll},
};
use tokio::{
    io::{AsyncRead, AsyncWrite, Interest, ReadBuf},
    net::{UnixListener, UnixStream},
    sync::{OwnedSemaphorePermit, Semaphore},
    time::{Duration, Instant, Sleep},
};
use tokio_stream::{Stream, StreamExt, wrappers::UnixListenerStream};
use tonic::transport::server::Connected;

pub(super) struct Endpoint {
    path: PathBuf,
    proof: PathBuf,
    identity: (u64, u64),
    _directory: fs::File,
}

fn same_socket(path: &Path, identity: (u64, u64)) -> bool {
    fs::symlink_metadata(path)
        .is_ok_and(|m| m.file_type().is_socket() && (m.dev(), m.ino()) == identity)
}

impl Drop for Endpoint {
    fn drop(&mut self) {
        for path in [&self.path, &self.proof] {
            if same_socket(path, self.identity) {
                let _ = fs::remove_file(path);
            }
        }
    }
}

// The lock lives in a fixed, sticky system directory. HOME, TMPDIR and
// the service data path are all caller-controlled and cannot name it.
pub(super) fn account_lock() -> io::Result<fs::File> {
    let uid = UnixStream::pair()?.0.peer_cred()?.uid();
    account_lock_in(Path::new("/tmp"), uid)
}

fn account_lock_in(parent: &Path, uid: u32) -> io::Result<fs::File> {
    use std::os::unix::fs::DirBuilderExt;
    let path = parent.join(format!(".mf-daemon-{uid}"));
    match fs::DirBuilder::new().mode(0o700).create(&path) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(e),
    }
    lock_directory(&path, uid)
}

fn lock_directory(folder: &Path, uid: u32) -> io::Result<fs::File> {
    let meta = fs::symlink_metadata(folder)?;
    if !meta.is_dir() || meta.uid() != uid || meta.mode() & 0o077 != 0 {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "Use a private directory owned by this account with mode 0700",
        ));
    }
    let directory = fs::File::open(folder)?;
    let opened = directory.metadata()?;
    if (opened.dev(), opened.ino()) != (meta.dev(), meta.ino()) {
        return Err(io::Error::other("Directory changed. Select it again"));
    }
    directory.try_lock().map_err(io::Error::from)?;
    Ok(directory)
}

fn ownership_link(folder: &Path, inode: u64) -> PathBuf {
    folder.join(format!(".mf-owner-{inode}"))
}

pub(super) async fn listen(
    folder: &Path,
    limits: Limits,
) -> io::Result<(Endpoint, impl Stream<Item = io::Result<Connection>>)> {
    let uid = UnixStream::pair()?.0.peer_cred()?.uid();
    let directory = lock_directory(folder, uid)?;
    let path = folder.join(SOCKET);
    // The staging name is shorter than the address clients use.
    std::os::unix::net::SocketAddr::from_pathname(&path).map_err(|_| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "The socket address is too long. Choose a shorter data directory path",
        )
    })?;
    // A refused connection alone may be between bind and listen. Only
    // recover a socket published with our private second link.
    if let Ok(old) = fs::symlink_metadata(&path) {
        let identity = (old.dev(), old.ino());
        let proof = ownership_link(folder, old.ino());
        if !old.file_type().is_socket()
            || old.uid() != uid
            || !same_socket(&proof, identity)
            || !matches!(tokio::time::timeout(limits.deadline(), UnixStream::connect(&path)).await,
                Ok(Err(e)) if e.kind()==io::ErrorKind::ConnectionRefused)
            || !same_socket(&path, identity)
            || !same_socket(&proof, identity)
        {
            return Err(io::ErrorKind::AddrInUse.into());
        }
        fs::remove_file(&path)?;
        fs::remove_file(proof)?;
    }
    // Publish only after bind, listen, private permissions and ownership
    // evidence. A hard link never replaces an unrelated directory entry.
    let staging = folder.join(format!(".mf{:08x}", u32::from_ne_bytes(super::random()?)));
    let listener = UnixListener::bind(&staging)?;
    let meta = fs::symlink_metadata(&staging)?;
    let proof = ownership_link(folder, meta.ino());
    let publish = || -> io::Result<()> {
        fs::set_permissions(&staging, fs::Permissions::from_mode(0o600))?;
        fs::hard_link(&staging, &proof)?;
        if let Err(e) = fs::hard_link(&proof, &path) {
            let _ = fs::remove_file(&proof);
            return Err(e);
        }
        Ok(())
    };
    let result = publish();
    let _ = fs::remove_file(&staging);
    result?;
    let endpoint = Endpoint {
        identity: (meta.dev(), meta.ino()),
        proof,
        _directory: directory,
        path,
    };
    let permits = Arc::new(Semaphore::new(limits.clients as usize));
    let connections = UnixListenerStream::new(listener).map(move |accepted| {
        let stream = accepted?;
        let session = Session::from_peer(uid, stream.peer_cred().ok().map(|c| c.uid()))?;
        let permit = permits
            .clone()
            .try_acquire_owned()
            .map_err(|_| io::ErrorKind::WouldBlock)?;
        Ok(Connection {
            stream,
            session: Arc::new(session),
            _permit: permit,
            deadline: Box::pin(tokio::time::sleep(limits.deadline())),
            timeout: limits.deadline(),
        })
    });
    Ok((endpoint, connections))
}

pub(super) struct Connection {
    stream: UnixStream,
    session: Arc<Session>,
    _permit: OwnedSemaphorePermit,
    deadline: Pin<Box<Sleep>>,
    timeout: Duration,
}

impl Connected for Connection {
    type ConnectInfo = Arc<Session>;
    fn connect_info(&self) -> Self::ConnectInfo {
        self.session.clone()
    }
}

impl AsyncRead for Connection {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        if self.deadline.as_mut().poll(cx).is_ready() {
            return Poll::Ready(Err(io::ErrorKind::TimedOut.into()));
        }
        if buf.remaining() == 0 {
            return Poll::Ready(Ok(()));
        }
        loop {
            match self.stream.poll_read_ready(cx)? {
                Poll::Pending => return Poll::Pending,
                Poll::Ready(()) => {}
            }
            let result = self.stream.try_io(Interest::READABLE, || {
                mf_platform::directory::receive_directory(&self.stream, buf.initialize_unfilled())
            });
            match result {
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => continue,
                Err(e) => return Poll::Ready(Err(e)),
                Ok((count, directory)) => {
                    if let Some(file) = directory {
                        self.session.attach(file)?;
                    }
                    buf.advance(count);
                    return Poll::Ready(Ok(()));
                }
            }
        }
    }
}

impl AsyncWrite for Connection {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        if self.deadline.as_mut().poll(cx).is_ready() {
            return Poll::Ready(Err(io::ErrorKind::TimedOut.into()));
        }
        let result = Pin::new(&mut self.stream).poll_write(cx, buf);
        // Until Negotiate succeeds the deadline is absolute. After that,
        // only outbound progress extends it. Partial reads cannot hold a slot.
        if matches!(result, Poll::Ready(Ok(n)) if n > 0) && self.session.handshake.get().is_some() {
            let next = Instant::now() + self.timeout;
            self.deadline.as_mut().reset(next);
        }
        result
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_flush(cx)
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_shutdown(cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::{FileTypeExt, symlink};

    #[test]
    fn published_socket_must_fit_the_platform_address() {
        use std::os::unix::net::SocketAddr;
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            let root = super::super::test_directory("length");
            let mut name = String::from("a");
            while SocketAddr::from_pathname(root.join(&name).join(SOCKET)).is_ok() {
                name.push('a');
            }
            let long = root.join(&name);
            name.pop();
            let short = root.join(name);
            for path in [&short, &long] {
                fs::create_dir(path).unwrap();
                fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
            }
            let limits = Limits::default();
            let (endpoint, incoming) = listen(&short, limits).await.unwrap();
            let client = UnixStream::connect(short.join(SOCKET)).await.unwrap();
            drop((client, incoming, endpoint));
            assert!(SocketAddr::from_pathname(long.join(".mf00000000")).is_ok());
            let Err(error) = listen(&long, limits).await else {
                panic!("unconnectable socket published");
            };
            assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
            assert!(error.to_string().contains("shorter"));
            assert_eq!(fs::read_dir(long).unwrap().count(), 0);
            fs::remove_dir_all(root).unwrap();
        });
    }

    #[test]
    fn account_and_data_locks_are_independent() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            let root = super::super::test_directory("lock");
            let uid = UnixStream::pair().unwrap().0.peer_cred().unwrap().uid();
            let account = account_lock_in(&root, uid).unwrap();
            assert!(account_lock_in(&root, uid).is_err());
            let data = lock_directory(&root, uid).unwrap();
            drop(account);
            assert!(lock_directory(&root, uid).is_err());
            let account = account_lock_in(&root, uid).unwrap();
            drop(data);
            assert!(lock_directory(&root, uid).is_ok());
            drop(account);
            fs::remove_dir_all(root).unwrap();
        });
    }

    #[test]
    fn silent_peers_expire_even_after_negotiation() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            let root = super::super::test_directory("idle");
            let limits = Limits {
                clients: 1,
                ..Limits::default()
            };
            let (endpoint, mut incoming) = listen(&root, limits).await.unwrap();
            for negotiated in [true, false] {
                let _peer = UnixStream::connect(&endpoint.path).await.unwrap();
                let mut connection = incoming.next().await.unwrap().unwrap();
                if negotiated {
                    connection.session.start(vec![]).unwrap();
                }
                let _excess = UnixStream::connect(&endpoint.path).await.unwrap();
                let excess = incoming.next().await;
                assert!(matches!(excess, Some(Err(e)) if e.kind() == io::ErrorKind::WouldBlock));
                let expired = Instant::now() - limits.deadline();
                connection.deadline.as_mut().reset(expired);
                connection.deadline.as_mut().await;
                let mut cx = Context::from_waker(std::task::Waker::noop());
                let mut byte = [0];
                let mut buf = ReadBuf::new(&mut byte);
                let read = Pin::new(&mut connection).poll_read(&mut cx, &mut buf);
                assert!(
                    matches!(read, Poll::Ready(Err(e)) if e.kind() == io::ErrorKind::TimedOut),
                    "negotiated={negotiated}"
                );
                let write = Pin::new(&mut connection).poll_write(&mut cx, &byte);
                assert!(
                    matches!(write, Poll::Ready(Err(e)) if e.kind() == io::ErrorKind::TimedOut)
                );
            }
            drop(incoming);
            drop(endpoint);
            fs::remove_dir(root).unwrap();
        });
    }

    #[test]
    fn listener_requires_private_directory_and_exclusive_socket() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            let root = super::super::test_directory("service");
            let name = root.join(SOCKET);
            let alias = root.join("alias");
            let limits = Limits::default();
            symlink(".", &alias).unwrap();
            assert!(listen(&alias, limits).await.is_err());
            fs::remove_file(&alias).unwrap();
            fs::set_permissions(&root, fs::Permissions::from_mode(0o755)).unwrap();
            assert!(listen(&root, limits).await.is_err());
            fs::set_permissions(&root, fs::Permissions::from_mode(0o700)).unwrap();
            fs::write(&name, b"keep").unwrap();
            assert!(listen(&root, limits).await.is_err());
            assert_eq!(fs::read(&name).unwrap(), b"keep");
            fs::remove_file(&name).unwrap();
            let unrelated = UnixListener::bind(&name).unwrap();
            assert!(listen(&root, limits).await.is_err());
            assert!(name.exists());
            drop(unrelated);
            // Even a refused connection is not evidence of ownership.
            let original = fs::symlink_metadata(&name).unwrap();
            assert!(listen(&root, limits).await.is_err());
            assert!(same_socket(&name, (original.dev(), original.ino())));
            fs::remove_file(&name).unwrap();
            let listener = listen(&root, limits).await.unwrap();
            let metadata = fs::symlink_metadata(&name).unwrap();
            assert!(metadata.file_type().is_socket());
            assert_eq!(metadata.mode() & 0o777, 0o600);
            assert!(listen(&root, limits).await.is_err());
            assert_eq!(fs::metadata(&name).unwrap().ino(), metadata.ino());
            drop(listener);
            assert!(!name.exists());
            fs::remove_dir(root).unwrap();
        });
    }
}
