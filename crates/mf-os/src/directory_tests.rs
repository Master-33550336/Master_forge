use super::{directory::receive_directory, send_directory};
use rustix::net::{SendAncillaryBuffer, SendAncillaryMessage, SendFlags, sendmsg};
use std::{
    fs::File,
    io::IoSlice,
    mem::MaybeUninit,
    os::{
        fd::AsFd,
        unix::{fs::MetadataExt, net::UnixStream},
    },
};

#[test]
fn only_one_directory_can_accompany_the_original_bytes() {
    let (tx, rx) = UnixStream::pair().unwrap();
    let dir = File::open(".").unwrap();
    let file = File::open("Cargo.toml").unwrap();
    let bytes = b"PRI * HTTP/2.0";
    assert!(send_directory::send(&tx, &file, bytes).is_err());
    assert!(send_directory::send(&tx, &dir, &[]).is_err());
    assert_eq!(send_directory::send(&tx, &dir, bytes).unwrap(), bytes.len());
    let mut buf = [0; 32];
    let (n, received) = receive_directory(&rx, &mut buf).unwrap();
    assert_eq!(&buf[..n], bytes);
    let original = dir.metadata().unwrap();
    let got = received.unwrap();
    let meta = got.metadata().unwrap();
    assert_eq!((meta.dev(), meta.ino()), (original.dev(), original.ino()));
    assert!(
        rustix::io::fcntl_getfd(&got)
            .unwrap()
            .contains(rustix::io::FdFlags::CLOEXEC)
    );
    for fds in [
        vec![file.as_fd()],
        vec![dir.as_fd(); 2],
        vec![dir.as_fd(); 8],
    ] {
        let mut storage = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(8))];
        let mut control = SendAncillaryBuffer::new(&mut storage);
        assert!(control.push(SendAncillaryMessage::ScmRights(&fds)));
        sendmsg(&tx, &[IoSlice::new(b"x")], &mut control, SendFlags::empty()).unwrap();
        assert!(receive_directory(&rx, &mut buf).is_err());
    }
}
