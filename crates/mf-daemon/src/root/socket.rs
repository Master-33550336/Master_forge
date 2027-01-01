//! Attach one session to one OS-checked connection, independent of HTTP/2 streams.
use super::Session;
use mf_wire::service::{Limits, SOCKET, peer_allowed};
use std::{
    fs, io,
    os::unix::fs::{FileTypeExt, MetadataExt, PermissionsExt},
    path::{Path, PathBuf},
    pin::Pin,
    sync::Arc,
    task::{Context, Poll},
};
use tokio::{
    io::{AsyncRead, AsyncWrite, ReadBuf},
    net::{UnixListener, UnixStream},
    sync::{OwnedSemaphorePermit, Semaphore},
    time::{Duration, Instant, Sleep},
};
use tokio_stream::{Stream, StreamExt, wrappers::UnixListenerStream};
use tonic::transport::server::Connected;

pub(super) struct Endpoint {
    path: PathBuf,
    inode: u64,
    _directory: fs::File,
}

impl Drop for Endpoint {
    fn drop(&mut self) {
        if fs::symlink_metadata(&self.path)
            .is_ok_and(|m| m.file_type().is_socket() && m.ino() == self.inode)
        {
            let _ = fs::remove_file(&self.path);
        }
    }
}

// A service started from a different data path still belongs to the same
// account. Lock the directory handle without creating files in the home.
pub(super) fn account_lock() -> io::Result<fs::File> {
    let home = std::env::home_dir().ok_or_else(|| {
        io::Error::other(
            "No home directory. Check the account settings before starting the service",
        )
    })?;
    let file = fs::File::open(home)?;
    let meta = file.metadata()?;
    if !meta.is_dir() || meta.uid() != UnixStream::pair()?.0.peer_cred()?.uid() {
        return Err(io::Error::other(
            "Use the home directory owned by this account",
        ));
    }
    file.try_lock().map_err(io::Error::from)?;
    Ok(file)
}

pub(super) async fn listen(
    folder: &Path,
    limits: Limits,
) -> io::Result<(Endpoint, impl Stream<Item = io::Result<Connection>>)> {
    let uid = UnixStream::pair()?.0.peer_cred()?.uid();
    let meta = fs::symlink_metadata(folder)?;
    if !meta.is_dir() || meta.uid() != uid || meta.mode() & 0o077 != 0 {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "Use a private directory owned by this account with mode 0700",
        ));
    }
    let path = folder.join(SOCKET);
    let directory = fs::File::open(folder)?;
    let opened = directory.metadata()?;
    if (opened.dev(), opened.ino()) != (meta.dev(), meta.ino()) {
        return Err(io::Error::other("Directory changed. Select it again"));
    }
    directory.try_lock().map_err(io::Error::from)?;
    // A crash releases both locks but leaves the socket name. Only a
    // refused connection to the same private socket proves it is stale.
    if let Ok(old) = fs::symlink_metadata(&path)
        && old.file_type().is_socket()
        && old.uid() == uid
    {
        match tokio::time::timeout(limits.deadline(), UnixStream::connect(&path)).await {
            Ok(Err(e)) if e.kind() == io::ErrorKind::ConnectionRefused => {
                let now = fs::symlink_metadata(&path)?;
                if now.file_type().is_socket() && (now.dev(), now.ino()) == (old.dev(), old.ino()) {
                    fs::remove_file(&path)?;
                }
            }
            _ => return Err(io::ErrorKind::AddrInUse.into()),
        }
    }
    let listener = UnixListener::bind(&path)?;
    let endpoint = Endpoint {
        inode: fs::symlink_metadata(&path)?.ino(),
        _directory: directory,
        path,
    };
    fs::set_permissions(&endpoint.path, fs::Permissions::from_mode(0o600))?;
    let permits = Arc::new(Semaphore::new(limits.clients as usize));
    let connections = UnixListenerStream::new(listener).map(move |accepted| {
        let stream = accepted?;
        if !peer_allowed(uid, stream.peer_cred().ok().map(|c| c.uid())) {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        let permit = permits
            .clone()
            .try_acquire_owned()
            .map_err(|_| io::ErrorKind::WouldBlock)?;
        Ok(Connection {
            stream,
            session: Arc::default(),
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
        Pin::new(&mut self.stream).poll_read(cx, buf)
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
        if matches!(result, Poll::Ready(Ok(n)) if n > 0) && self.session.nonce.get().is_some() {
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
    use std::os::unix::fs::{DirBuilderExt, FileTypeExt, symlink};

    #[test]
    fn silent_peers_expire_even_after_negotiation() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            let root = Path::new("../../target").join(format!("idle-{}", std::process::id()));
            fs::DirBuilder::new().mode(0o700).create(&root).unwrap();
            let limits = Limits {
                clients: 1,
                ..Limits::default()
            };
            let (endpoint, mut incoming) = listen(&root, limits).await.unwrap();
            for negotiated in [true, false] {
                let _peer = UnixStream::connect(&endpoint.path).await.unwrap();
                let mut connection = incoming.next().await.unwrap().unwrap();
                if negotiated {
                    connection.session.start().unwrap();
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
            let root = Path::new("../../target").join(format!("service-{}", std::process::id()));
            fs::DirBuilder::new().mode(0o700).create(&root).unwrap();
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
