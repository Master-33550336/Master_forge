//! Start the installed service on explicit request. The client never runs
//! project programs, searches PATH or passes its environment to the service.
use mf_wire::service::Limits;
use std::{
    env, fs,
    io::{self, Read},
    os::unix::{fs::MetadataExt, process::CommandExt},
    path::Path,
    process::{Command, Stdio},
    sync::mpsc,
};

pub(super) fn start(directory: &Path) -> io::Result<u32> {
    let home =
        env::home_dir().ok_or_else(|| io::Error::other("Check the account home directory"))?;
    let client = env::current_exe()?.canonicalize()?;
    let daemon = client.with_file_name("mf-daemon");
    let meta = daemon.symlink_metadata()?;
    if !meta.is_file() || meta.uid() != client.metadata()?.uid() || meta.mode() & 0o022 != 0 {
        return Err(io::Error::other(
            "Check ownership and permissions of the installed service",
        ));
    }
    let mut child = Command::new(daemon)
        .env_clear()
        .env("HOME", home)
        .arg(std::path::absolute(directory)?)
        .current_dir("/")
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let mut output = child.stdout.take().expect("piped service output");
    let (tx, rx) = mpsc::sync_channel(1);
    let reader = std::thread::Builder::new().spawn(move || {
        let mut line = [0; 6];
        let _ = tx.send(output.read_exact(&mut line).is_ok() && line == *b"ready\n");
    });
    if reader.is_ok() && rx.recv_timeout(Limits::default().deadline()) == Ok(true) {
        return Ok(child.id());
    }
    let _ = child.kill();
    child.wait()?;
    Err(io::Error::other(
        "No readiness reply. Check directory permissions and whether a service is already running",
    ))
}
