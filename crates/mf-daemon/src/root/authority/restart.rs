//! Only the parent keeps the installation between restarts. It cannot be
//! configured through a directory, an argument or the environment.
use super::{Error, Peer, Project, Result, random, tests::try_fixture};
use std::{fs, path::Path, process};

const WRONG_PARENT: &str = "Disposable restart installation belongs to another test process";

pub(super) struct Installation {
    owner: u32,
    key: [u8; 32],
}

impl Installation {
    pub(super) fn new() -> Self {
        Self {
            owner: process::id(),
            key: random().unwrap(),
        }
    }

    pub(super) fn open(&self, root: &Path, peer: Peer, create: bool) -> Result<Project> {
        if self.owner != process::id() {
            eprintln!("{WRONG_PARENT}");
            return Err(Error::Unavailable);
        }
        try_fixture(root, peer, self.key, create)
    }
}

#[test]
fn installation_is_process_local() {
    let mut installation = Installation::new();
    installation.owner ^= 1;
    let peer = Peer {
        principal: 1,
        session: 3,
    };
    assert!(matches!(
        installation.open(Path::new(""), peer, false),
        Err(Error::Unavailable)
    ));
}

#[test]
fn release_daemon_excludes_the_restart_installation() {
    let test = std::env::current_exe().unwrap();
    let target = test.ancestors().nth(3).unwrap();
    let marker = READY.as_bytes();
    let contains = |bytes: &[u8]| bytes.windows(marker.len()).any(|w| w == marker);
    // Positive control. An optimized-away check must not give a false pass.
    let test_bytes = fs::read(&test).unwrap();
    assert!(contains(&test_bytes));
    assert!(
        test_bytes
            .windows(WRONG_PARENT.len())
            .any(|w| w == WRONG_PARENT.as_bytes())
    );
    // The workspace checks already build both profiles. Standalone unit
    // tests also need a current release executable and its compiler inputs.
    if !target.ends_with("xtask-checks") {
        assert!(
            process::Command::new(env!("CARGO"))
                .args([
                    "build",
                    "--offline",
                    "--locked",
                    "--release",
                    "--bin",
                    "mf-daemon"
                ])
                .env("CARGO_TARGET_DIR", target)
                .status()
                .unwrap()
                .success()
        );
    }
    let release = target.join("release");
    let inputs = fs::read_to_string(release.join("mf-daemon.d")).unwrap();
    assert!(inputs.contains("root/authority.rs"));
    assert!(!inputs.contains("root/authority/restart.rs"));
    let binary = fs::read(release.join("mf-daemon")).unwrap();
    assert!(!contains(&binary));
    assert!(
        !binary
            .windows(WRONG_PARENT.len())
            .any(|w| w == WRONG_PARENT.as_bytes())
    );
}

const CHILD: &str = "root::authority::restart::restart_child";
const READY: &str = "disposable service ready";

struct Running(process::Child);

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

impl Installation {
    fn start(&self, root: &Path) -> Running {
        use std::io::{BufRead, BufReader, Write};
        assert_eq!(self.owner, process::id());
        let mut daemon = Running(
            process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", CHILD, "--nocapture"])
                .current_dir(root)
                .env_clear()
                .stdin(process::Stdio::piped())
                .stdout(process::Stdio::piped())
                .spawn()
                .unwrap(),
        );
        daemon
            .0
            .stdin
            .as_mut()
            .unwrap()
            .write_all(&self.key)
            .unwrap();
        let output = daemon.0.stdout.take().unwrap();
        let (send, ready) = std::sync::mpsc::channel();
        let reader = std::thread::spawn(move || {
            for line in BufReader::new(output)
                .lines()
                .map_while(std::result::Result::ok)
            {
                if line.ends_with(READY) {
                    let _ = send.send(());
                    break;
                }
            }
        });
        ready
            .recv_timeout(std::time::Duration::from_secs(20))
            .expect("test daemon did not open the catalog");
        reader.join().unwrap();
        daemon
    }
}

fn client() -> std::path::PathBuf {
    let test = std::env::current_exe().unwrap();
    let target = test.ancestors().nth(3).unwrap();
    if !target.ends_with("xtask-checks") {
        assert!(
            process::Command::new(env!("CARGO"))
                .args([
                    "build",
                    "--offline",
                    "--locked",
                    "-p",
                    "mf-client",
                    "--bin",
                    "mf"
                ])
                .env("CARGO_TARGET_DIR", target)
                .status()
                .unwrap()
                .success()
        );
    }
    target.join("debug/mf")
}

#[test]
fn killed_after_acceptance_replays_the_same_receipt() {
    use mf_platform::store::RevisionType;
    use std::os::unix::process::ExitStatusExt;
    let cli = client();
    let root = crate::root::test_directory("restart");
    let installation = Installation::new();
    let mut project = installation.open(&root, local_peer(), true).unwrap();
    let object = project
        .broker
        .stage_intent(project.owner, b"artifact", RevisionType::Report, "fixture")
        .unwrap()
        .to_hex();
    drop(project);
    let call = |args: &[&str]| {
        let output = process::Command::new(&cli)
            .current_dir(&root)
            .env_clear()
            .args(args)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap()
    };
    let submit = || call(&["submit", ".", "42", "83", "0", &object, "bytes", "1", "0"]);
    let mut daemon = installation.start(&root);
    let first = submit();
    assert_eq!(
        first.trim(),
        format!("Project 42, request 83, revision 1, object {object}")
    );
    daemon.0.kill().unwrap();
    assert_eq!(daemon.0.wait().unwrap().signal(), Some(9));
    drop(daemon);
    let daemon = installation.start(&root);
    assert_eq!(submit(), first);
    assert_eq!(call(&["watch", ".", "42", "1", "0"]).lines().count(), 1);
    assert!(call(&["watch", ".", "42", "1", "1"]).is_empty());
    drop(daemon);
    fs::remove_dir_all(root).unwrap();
}

impl Drop for Installation {
    fn drop(&mut self) {
        self.key.fill(0);
        std::hint::black_box(&self.key);
    }
}

fn local_peer() -> Peer {
    use std::os::unix::fs::MetadataExt;
    let uid = fs::metadata(".").unwrap().uid();
    let session = crate::root::Session::from_peer(uid, Some(uid)).unwrap();
    session.start(vec![]).unwrap();
    session.handshake.get().unwrap().peer
}

fn reopen(mut pipe: &fs::File) -> Result<Project> {
    use std::{io::Read, os::unix::fs::FileTypeExt};
    if !pipe
        .metadata()
        .map_err(|_| Error::Unavailable)?
        .file_type()
        .is_fifo()
    {
        return Err(Error::Unavailable);
    }
    let mut installation = Installation {
        owner: process::id(),
        key: [0; 32],
    };
    pipe.read_exact(&mut installation.key)
        .map_err(|_| Error::Unavailable)?;
    installation.open(Path::new("."), local_peer(), false)
}

#[test]
fn restart_child() {
    use crate::root::{Service, socket};
    use mf_wire::service::{Limits, control_server::ControlServer};
    use std::{io::Read, os::fd::AsFd};
    use tonic::transport::Server;
    if !std::env::args()
        .skip(1)
        .eq(["--exact", CHILD, "--nocapture"])
    {
        assert!(matches!(
            reopen(&fs::File::open(".").unwrap()),
            Err(Error::Unavailable)
        ));
        let (reader, writer) = std::io::pipe().unwrap();
        drop(writer);
        assert!(matches!(
            reopen(&fs::File::from(std::os::fd::OwnedFd::from(reader))),
            Err(Error::Unavailable)
        ));
        return;
    }
    let root = std::env::current_dir().unwrap();
    assert_eq!(
        root.parent().unwrap(),
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target")
            .canonicalize()
            .unwrap()
    );
    assert!(
        root.file_name()
            .unwrap()
            .to_str()
            .unwrap()
            .starts_with("restart-")
    );
    let mut pipe = fs::File::from(std::io::stdin().as_fd().try_clone_to_owned().unwrap());
    let project = reopen(&pipe).unwrap();
    // A failed parent must not leave a test service behind.
    std::thread::spawn(move || {
        let _ = pipe.read(&mut [0]);
        process::exit(1);
    });
    let limits = Limits::default();
    let service = ControlServer::new(Service::new(limits, || Ok(2), [project]).unwrap())
        .max_decoding_message_size(limits.frame_bytes as usize)
        .max_encoding_message_size(limits.frame_bytes as usize);
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(async {
            let (_endpoint, incoming) = socket::listen(Path::new("."), limits).await.unwrap();
            println!("{READY}");
            Server::builder()
                .timeout(limits.deadline())
                .serve_with_incoming(service, incoming)
                .await
                .unwrap();
        });
}
