use sha2::{Digest, Sha256};
use std::{
    fs,
    path::{Path, PathBuf},
};

fn hash(bytes: impl AsRef<[u8]>) -> String {
    hex::encode(Sha256::digest(bytes))
}

/// One line for each file below `folder`, by its name from there.
fn files(folder: &Path, skip: &str) -> String {
    fn walk(at: PathBuf, name: String, all: &mut Vec<(String, PathBuf)>) {
        if !at.is_dir() {
            all.push((name, at));
            return;
        }
        for entry in fs::read_dir(at).unwrap() {
            let entry = entry.unwrap();
            let own = entry.file_name().into_string().unwrap();
            walk(entry.path(), format!("{name}/{own}"), all);
        }
    }
    let mut all = vec![("Cargo.toml".to_owned(), folder.join("Cargo.toml"))];
    walk(folder.join("src"), "src".into(), &mut all);
    all.sort();
    assert!(all.len() > 2);
    (all.iter().filter(|(name, _)| name != skip))
        .map(|(name, path)| format!("{name} {}\n", hash(fs::read(path).unwrap())))
        .collect()
}

/// The checker names every build by its sources. Each library also names the
/// one below it, so a change anywhere below is a new build of all above. The
/// front belongs to every build.
#[test]
fn every_build_has_the_digest_of_its_sources() {
    let checker = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    // The value that the first library pins for its locked packages.
    let packages = "17641dd95dbe8ce988716b2d260055b629d4e45e228747461c88a9702be18421";
    let pinned = fs::read_to_string(checker.join("legacy/tests/identity.rs")).unwrap();
    assert!(pinned.contains(packages));

    // The digests cannot cover themselves. Their file holds nothing else.
    let holder = "src/engine/builds.rs";
    let named = fs::read_to_string(checker.join(holder)).unwrap();
    // Thresholds become exact numbers in this file of the shared types.
    let numbers = fs::read(checker.join("../mf-types/src/dyadic.rs")).unwrap();
    let front = files(checker, holder) + &format!("dyadic.rs {}\n", hash(numbers));

    let mut below = format!("packages {packages}\n");
    let (mut libraries, mut builds) = (vec![], vec![]);
    for folder in ["legacy", "j2", "j3"] {
        let library = hash(below + &files(&checker.join(folder), ""));
        builds.push(hash(format!("library {library}\n{front}")));
        below = format!("below {library}\n");
        libraries.push(library);
    }
    let written: Vec<_> = (named.lines())
        .filter_map(|l| l.trim().strip_prefix('"')?.strip_suffix("\","))
        .collect();
    assert_eq!(written, [libraries, builds].concat());
    let code = named
        .lines()
        .filter(|l| !l.trim().starts_with("//") && !l.trim().starts_with('"'));
    assert_eq!(
        code.filter(|l| !l.is_empty()).collect::<Vec<_>>(),
        [
            "pub(super) const LIBRARIES: [&str; 3] = [",
            "];",
            "pub(super) const BUILDS: [&str; 3] = [",
            "];"
        ]
    );
}
