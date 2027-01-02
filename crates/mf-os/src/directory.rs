//! Resolve the portable manifest from the selected directory, never from a pathname.
use rustix::fs::{AtFlags, FileType, Mode, OFlags, openat, statat};
use std::{fs::File, io, os::unix::fs::MetadataExt};

pub struct Directory {
    file: File,
    identity: (u64, u64),
}

fn identity(file: &File) -> io::Result<(u64, u64)> {
    let metadata = file.metadata()?;
    if !metadata.is_dir() || metadata.nlink() == 0 {
        return Err(io::ErrorKind::NotADirectory.into());
    }
    // Darwin's dev_t is a signed 32-bit quantity. Preserve its bits.
    #[cfg(target_os = "macos")]
    let device = u64::from(metadata.dev() as u32);
    #[cfg(not(target_os = "macos"))]
    let device = metadata.dev();
    Ok((device, metadata.ino()))
}

impl Directory {
    pub fn retain(file: File) -> io::Result<Self> {
        Ok(Self {
            identity: identity(&file)?,
            file,
        })
    }

    pub fn identity(&self) -> io::Result<(u64, u64)> {
        if identity(&self.file)? != self.identity {
            return Err(io::Error::other("Directory changed. Select it again."));
        }
        Ok(self.identity)
    }

    /// Only an absent metadata folder is an empty preview. A collision or
    /// an incomplete existing folder requires a read-only recovery view.
    pub fn manifest(&self) -> io::Result<Option<File>> {
        self.identity()?;
        let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::NONBLOCK;
        let private = match openat(
            &self.file,
            ".masterforge",
            flags | OFlags::DIRECTORY,
            Mode::empty(),
        ) {
            Ok(fd) => fd,
            Err(rustix::io::Errno::NOENT) => return Ok(None),
            Err(e) => return Err(e.into()),
        };
        let before = statat(&private, "project", AtFlags::SYMLINK_NOFOLLOW)?;
        if FileType::from_raw_mode(before.st_mode) != FileType::RegularFile || before.st_nlink != 1
        {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let fd = openat(&private, "project", flags, Mode::empty())?;
        let after = rustix::fs::fstat(&fd)?;
        if (before.st_dev, before.st_ino) != (after.st_dev, after.st_ino)
            || FileType::from_raw_mode(after.st_mode) != FileType::RegularFile
            || after.st_nlink != 1
        {
            return Err(io::Error::other("Manifest changed. Reopen the folder."));
        }
        Ok(Some(fd.into()))
    }
}

#[cfg(test)]
#[test]
fn changed_directory_cannot_be_used() {
    let mut dir = Directory::retain(File::open(".").unwrap()).unwrap();
    dir.identity.1 ^= 1;
    assert!(dir.identity().is_err());
    assert!(dir.manifest().is_err());
}

/// Read the stream normally when no descriptor accompanies the bytes.
/// Ancillary iterators own and close all descriptors, including on refusal.
pub fn receive_directory(
    socket: impl std::os::fd::AsFd,
    bytes: &mut [u8],
) -> io::Result<(usize, Option<File>)> {
    use rustix::net::{RecvAncillaryBuffer, RecvAncillaryMessage, RecvFlags, ReturnFlags, recvmsg};
    use std::{io::IoSliceMut, mem::MaybeUninit};
    let mut storage = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(2))];
    let mut control = RecvAncillaryBuffer::new(&mut storage);
    #[cfg(target_os = "linux")]
    let flags = RecvFlags::CMSG_CLOEXEC;
    #[cfg(not(target_os = "linux"))]
    let flags = RecvFlags::empty();
    let msg = recvmsg(socket, &mut [IoSliceMut::new(bytes)], &mut control, flags)?;
    if msg
        .flags
        .intersects(ReturnFlags::CTRUNC | ReturnFlags::TRUNC)
    {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut directory = None;
    for item in control.drain() {
        let RecvAncillaryMessage::ScmRights(fds) = item else {
            return Err(io::ErrorKind::InvalidData.into());
        };
        for fd in fds {
            if directory.is_some() || msg.bytes == 0 {
                return Err(io::ErrorKind::InvalidData.into());
            }
            #[cfg(not(target_os = "linux"))]
            rustix::io::fcntl_setfd(&fd, rustix::io::FdFlags::CLOEXEC)?;
            let file = File::from(fd);
            if !file.metadata()?.is_dir() {
                return Err(io::ErrorKind::NotADirectory.into());
            }
            directory = Some(file);
        }
    }
    Ok((msg.bytes, directory))
}
