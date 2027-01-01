//! Attach one session to one OS-checked connection, independent of HTTP/2 streams.
use super::Session;
use mf_wire::service::{Limits, SOCKET, peer_allowed};
use std::{
    fs, io,
    os::unix::fs::{MetadataExt, PermissionsExt},
    path::{Path, PathBuf},
    pin::Pin,
    sync::Arc,
    task::{Context, Poll},
};
use tokio::{
    io::{AsyncRead, AsyncWrite, ReadBuf},
    net::{UnixListener, UnixStream},
    sync::{OwnedSemaphorePermit, Semaphore},
    time::Sleep,
};
use tokio_stream::{Stream, StreamExt, wrappers::UnixListenerStream};
use tonic::transport::server::Connected;

pub(super) struct Endpoint {
    path: PathBuf,
    inode: u64,
}

impl Drop for Endpoint {
    fn drop(&mut self) {
        if fs::symlink_metadata(&self.path).is_ok_and(|m| m.ino() == self.inode) {
            let _ = fs::remove_file(&self.path);
        }
    }
}

pub(super) fn listen(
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
    // Binding exclusively also refuses an existing unrelated file.
    let listener = UnixListener::bind(&path)?;
    let endpoint = Endpoint {
        inode: fs::symlink_metadata(&path)?.ino(),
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
            hello: Box::pin(tokio::time::sleep(limits.deadline())),
        })
    });
    Ok((endpoint, connections))
}

pub(super) struct Connection {
    stream: UnixStream,
    session: Arc<Session>,
    _permit: OwnedSemaphorePermit,
    hello: Pin<Box<Sleep>>,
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
        if self.session.nonce.get().is_none() && self.hello.as_mut().poll(cx).is_ready() {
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
        Pin::new(&mut self.stream).poll_write(cx, buf)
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
    fn listener_requires_private_directory_and_exclusive_socket() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let _enter = runtime.enter();
        let root = Path::new("../../target").join(format!("service-{}", std::process::id()));
        fs::DirBuilder::new().mode(0o700).create(&root).unwrap();
        let name = root.join(SOCKET);
        let alias = root.join("alias");
        let limits = Limits::default();
        symlink(".", &alias).unwrap();
        assert!(listen(&alias, limits).is_err());
        fs::remove_file(&alias).unwrap();
        fs::set_permissions(&root, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(listen(&root, limits).is_err());
        fs::set_permissions(&root, fs::Permissions::from_mode(0o700)).unwrap();
        fs::write(&name, b"keep").unwrap();
        assert!(listen(&root, limits).is_err());
        assert_eq!(fs::read(&name).unwrap(), b"keep");
        fs::remove_file(&name).unwrap();
        let listener = listen(&root, limits).unwrap();
        let metadata = fs::symlink_metadata(&name).unwrap();
        assert!(metadata.file_type().is_socket());
        assert_eq!(metadata.mode() & 0o777, 0o600);
        assert!(listen(&root, limits).is_err());
        assert_eq!(fs::metadata(&name).unwrap().ino(), metadata.ino());
        drop(listener);
        assert!(!name.exists());
        fs::remove_dir(root).unwrap();
    }
}
