//! A restart test keeps the installation in one process. It cannot be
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
    let marker = WRONG_PARENT.as_bytes();
    let contains = |bytes: &[u8]| bytes.windows(marker.len()).any(|w| w == marker);
    // Positive control. An optimized-away check must not give a false pass.
    assert!(contains(&fs::read(&test).unwrap()));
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
    assert!(!contains(&fs::read(release.join("mf-daemon")).unwrap()));
}
