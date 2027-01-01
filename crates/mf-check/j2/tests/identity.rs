use sha2::{Digest, Sha256};
use std::{fs, path::Path};

/// The checker names every build by its sources. Each library also names the
/// one below it, so a change anywhere below is a new build of all above.
#[test]
fn every_build_has_the_digest_of_its_sources() {
    let checker = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let named = fs::read_to_string(checker.join("src/engine/revision.rs")).unwrap();
    // The value that the first library pins for its locked packages.
    let packages = "17641dd95dbe8ce988716b2d260055b629d4e45e228747461c88a9702be18421";
    let pinned = fs::read_to_string(checker.join("legacy/tests/identity.rs")).unwrap();
    assert!(pinned.contains(packages));

    let mut below = format!("packages {packages}\n");
    for (revision, folder) in [("J1", "legacy"), ("J2", "j2"), ("J3", "j3")] {
        let root = checker.join(folder);
        let mut files: Vec<_> = fs::read_dir(root.join("src"))
            .unwrap()
            .map(|f| f.unwrap().path())
            .collect();
        files.push(root.join("Cargo.toml"));
        files.sort_by_key(|f| f.file_name().unwrap().to_owned());
        let mut text = below;
        for f in files {
            let digest = hex::encode(Sha256::digest(fs::read(&f).unwrap()));
            text += &format!("{} {digest}\n", f.file_name().unwrap().to_str().unwrap());
        }
        let build = hex::encode(Sha256::digest(&text));
        assert!(
            named.contains(&format!("Self::{revision} => \"{build}\",")),
            "{revision} is {build}\n{text}"
        );
        below = format!("below {build}\n");
    }
}
