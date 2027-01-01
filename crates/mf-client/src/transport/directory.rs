//! Pass a picker handle once, with the first outgoing bytes after negotiation.
//! This leaves HTTP/2 framing and message encoding untouched.
use std::{
    fs::File,
    io,
    pin::Pin,
    sync::{Arc, OnceLock},
    task::{Context, Poll},
};
use tokio::{
    io::{AsyncRead, AsyncWrite, Interest, ReadBuf},
    net::UnixStream,
};

pub(super) struct Stream {
    pub socket: UnixStream,
    pub directory: Arc<OnceLock<File>>,
    pub sent: bool,
}

impl AsyncRead for Stream {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        Pin::new(&mut self.socket).poll_read(cx, buf)
    }
}

impl AsyncWrite for Stream {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bytes: &[u8],
    ) -> Poll<io::Result<usize>> {
        if !self.sent
            && !bytes.is_empty()
            && let Some(dir) = self.directory.get()
        {
            loop {
                std::task::ready!(self.socket.poll_write_ready(cx))?;
                match self.socket.try_io(Interest::WRITABLE, || {
                    mf_os::send_directory::send(&self.socket, dir, bytes)
                }) {
                    Err(err) if err.kind() == io::ErrorKind::WouldBlock => continue,
                    Err(err) => return Poll::Ready(Err(err)),
                    Ok(n) => {
                        self.sent = true;
                        return Poll::Ready(Ok(n));
                    }
                }
            }
        }
        Pin::new(&mut self.socket).poll_write(cx, bytes)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.socket).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.socket).poll_shutdown(cx)
    }
}

#[test]
fn sends_once_after_selection() {
    use std::future::poll_fn;
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(async {
            let (socket, _peer) = UnixStream::pair().unwrap();
            let directory = Arc::new(OnceLock::new());
            let mut stream = Stream {
                socket,
                directory: directory.clone(),
                sent: false,
            };
            let send =
                |stream: &mut Stream, cx: &mut Context<'_>| Pin::new(stream).poll_write(cx, b"x");
            assert_eq!(poll_fn(|cx| send(&mut stream, cx)).await.unwrap(), 1);
            assert!(!stream.sent);
            directory.set(File::open(".").unwrap()).unwrap();
            assert_eq!(poll_fn(|cx| send(&mut stream, cx)).await.unwrap(), 1);
            assert!(stream.sent);
            assert!(directory.set(File::open(".").unwrap()).is_err());
            assert_eq!(poll_fn(|cx| send(&mut stream, cx)).await.unwrap(), 1);
        });
}
