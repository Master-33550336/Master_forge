//! The only OS operation available to the local client transport.
use rustix::net::{SendAncillaryBuffer, SendAncillaryMessage, SendFlags, sendmsg};
use std::{
    fs::File,
    io::{self, IoSlice},
    mem::MaybeUninit,
    os::fd::AsFd,
};

/// Attach one open directory to the next bytes on a verified Unix stream.
/// A positive short write has already transferred the handle.
pub fn send(socket: impl AsFd, directory: &File, bytes: &[u8]) -> io::Result<usize> {
    if bytes.is_empty() || !directory.metadata()?.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Select an open directory and retry the request.",
        ));
    }
    let mut storage = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(1))];
    let rights = [directory.as_fd()];
    let mut control = SendAncillaryBuffer::new(&mut storage);
    if !control.push(SendAncillaryMessage::ScmRights(&rights)) {
        return Err(io::Error::other(
            "Cannot pass this directory. Reconnect and retry.",
        ));
    }
    let n = sendmsg(
        socket,
        &[IoSlice::new(bytes)],
        &mut control,
        SendFlags::empty(),
    )?;
    if n == 0 {
        return Err(io::ErrorKind::WriteZero.into());
    }
    Ok(n)
}
