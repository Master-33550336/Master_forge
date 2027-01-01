//! Command handlers for folder projects and views.

// JOIN: bind the inspected bytes to the approved preview and the live grant.
#[cfg(unix)]
#[cfg_attr(not(test), expect(dead_code, reason = "awaiting directory admission"))]
pub(crate) fn inspect_folder(
    directory: &mf_platform::directory::Directory,
    byte_limit: usize,
    supported: &[&str],
) -> Result<Option<(mf_types::records::ProjectManifest, mf_types::ObjectId)>, &'static str> {
    directory
        .manifest()
        .map_err(|_| "Cannot verify the manifest path. Reopen read-only for recovery.")?
        .map(|file| inspect_manifest(file, byte_limit, supported))
        .transpose()
}

#[cfg_attr(not(test), expect(dead_code, reason = "awaiting directory admission"))]
pub(crate) fn inspect_manifest(
    file: std::fs::File,
    byte_limit: usize,
    supported: &[&str],
) -> Result<(mf_types::records::ProjectManifest, mf_types::ObjectId), &'static str> {
    use mf_types::{ObjectType, records::ProjectManifest};
    use std::io::Read;
    let limit = byte_limit.min(mf_wire::MAX_BYTES);
    let metadata = file
        .metadata()
        .map_err(|_| "Cannot inspect the manifest. Check read access.")?;
    if !metadata.is_file() || metadata.len() > limit as u64 {
        return Err("Expected a bounded regular manifest. Open the folder read-only for recovery.");
    }
    let mut bytes = Vec::new();
    file.take(limit as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "Cannot read the manifest. Check the folder and reopen read-only.")?;
    if bytes.len() as u64 != metadata.len() {
        return Err("Manifest changed during inspection. Reopen the folder read-only.");
    }
    let manifest = ProjectManifest::decode(&bytes, limit, mf_wire::MAX_DEPTH)
        .map_err(|_| "Invalid project manifest. Open the folder read-only for recovery.")?;
    if manifest
        .features
        .0
        .iter()
        .any(|name| !supported.contains(&name.as_str()))
    {
        return Err("Unsupported manifest feature. Open read-only or update the service.");
    }
    Ok((manifest, ObjectType::BLOB.id_of(&bytes)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use mf_types::records::{ProjectManifest, Set};
    use std::{
        fs::{self, File},
        path::Path,
    };

    #[test]
    fn inspection_reads_only_the_complete_bounded_manifest() {
        let root = Path::new("../../target").join(format!("inspect-{}", std::process::id()));
        fs::create_dir_all(root.parent().unwrap()).unwrap();
        fs::create_dir(&root).unwrap();
        let private = root.join(".masterforge");
        fs::create_dir(&private).unwrap();
        let path = private.join("project");
        let script = root.join("build.rs");
        fs::write(&script, b"compile_error!(\"do not run\");").unwrap();
        let mut manifest = ProjectManifest {
            uuid: [1; 16],
            revision: 1,
            features: Set(vec![]),
            references: vec![],
            environment: [2; 32],
        };
        let bytes = manifest
            .encode(mf_wire::MAX_BYTES, mf_wire::MAX_DEPTH)
            .unwrap();
        fs::write(&path, &bytes).unwrap();
        let read = |cap| inspect_manifest(File::open(&path).unwrap(), cap, &[]);
        let (parsed, id) = read(bytes.len()).unwrap();
        assert_eq!(parsed, manifest);
        assert_eq!(id, mf_types::ObjectType::BLOB.id_of(&bytes));
        assert!(read(bytes.len() - 1).is_err());
        assert_eq!(fs::read(&path).unwrap(), bytes);
        manifest.features.0.push("future".into());
        for bad in [
            bytes[..bytes.len() - 1].to_vec(),
            [bytes.as_slice(), &[0]].concat(),
            manifest
                .encode(mf_wire::MAX_BYTES, mf_wire::MAX_DEPTH)
                .unwrap(),
        ] {
            fs::write(&path, &bad).unwrap();
            assert!(read(bad.len()).is_err());
            assert_eq!(fs::read(&path).unwrap(), bad);
        }
        assert_eq!(
            fs::read(&script).unwrap(),
            b"compile_error!(\"do not run\");"
        );
        assert_eq!(fs::read_dir(&root).unwrap().count(), 2);
        fs::remove_dir_all(root).unwrap();
    }
}

#[cfg(all(unix, test))]
#[test]
fn folder_preview_is_inert_and_stays_under_the_received_directory() {
    use mf_platform::directory::Directory;
    use mf_types::records::{ProjectManifest, Set};
    use std::{
        fs::{self, File},
        os::unix::fs::{PermissionsExt, symlink},
    };

    let parent = std::path::Path::new("../../target");
    fs::create_dir_all(parent).unwrap();
    let root = parent.join(format!("open-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let project = root.join("selected");
    fs::create_dir(&project).unwrap();
    let script = project.join("configure");
    let text = b"#!/bin/sh\ntouch ran-on-open\n";
    fs::write(&script, text).unwrap();
    fs::set_permissions(&script, fs::Permissions::from_mode(0o700)).unwrap();
    assert!(Directory::retain(File::open(&script).unwrap()).is_err());
    let directory = Directory::retain(File::open(&project).unwrap()).unwrap();
    let read = || inspect_folder(&directory, mf_wire::MAX_BYTES, &[]);
    assert_eq!(read().unwrap(), None);
    assert_eq!(fs::read_dir(&project).unwrap().count(), 1);
    let manifest = ProjectManifest {
        uuid: [1; 16],
        revision: 1,
        features: Set(vec![]),
        references: vec![],
        environment: [2; 32],
    };
    let bytes = manifest
        .encode(mf_wire::MAX_BYTES, mf_wire::MAX_DEPTH)
        .unwrap();
    let private = project.join(".masterforge");
    let file = private.join("project");
    let other = root.join("project");
    fs::write(&other, &bytes).unwrap();
    symlink("..", &private).unwrap();
    assert!(read().is_err());
    fs::remove_file(&private).unwrap();
    fs::create_dir(&private).unwrap();
    symlink("../../project", &file).unwrap();
    assert!(read().is_err());
    fs::remove_file(&file).unwrap();
    fs::hard_link(&other, &file).unwrap();
    assert!(read().is_err());
    fs::remove_file(&file).unwrap();
    fs::write(&file, &bytes).unwrap();
    assert_eq!(read().unwrap().unwrap().0, manifest);
    assert_eq!(fs::read(&file).unwrap(), bytes);
    assert_eq!(fs::read(&script).unwrap(), text);
    assert_eq!(fs::read_dir(&private).unwrap().count(), 1);
    assert_eq!(fs::read_dir(&project).unwrap().count(), 2);
    fs::remove_dir_all(&root).unwrap();
}
