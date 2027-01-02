//! Checks on record references. The caller supplies the daemon's observation,
//! live grant and independent approval after checking peer, scope and rights.
use super::*;
use crate::ObjectType;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdoptionError {
    Codec(Reason),
    Denied,
    HandleRequired,
    NonDirectory,
    IdentityUnavailable,
    ConsentRequired,
    DirectoryChanged,
    GrantChanged,
    PreviewChanged,
    ConsentChanged,
    BindingChanged,
    InvalidManifest,
    UnsupportedManifest,
}

impl std::fmt::Display for AdoptionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Codec(error) => return error.fmt(f),
            Self::Denied => "Peer check failed. Open a verified session.",
            Self::HandleRequired => "No open handle was received. Pick a directory again.",
            Self::NonDirectory => "The handle is for a file. Pick a directory.",
            Self::IdentityUnavailable => "Cannot read the directory identity. Check the volume.",
            Self::ConsentRequired => "Manifest creation needs approval. Confirm the preview.",
            Self::DirectoryChanged => "The directory changed. Open it again.",
            Self::GrantChanged => "The directory grant changed. Request a new preview.",
            Self::PreviewChanged => "The preview changed. Review it again.",
            Self::ConsentChanged => "The approval no longer matches. Confirm a fresh preview.",
            Self::BindingChanged => "The project binding changed. Check the project and directory.",
            Self::InvalidManifest => "Invalid project file. Open read-only to recover it.",
            Self::UnsupportedManifest => {
                "Unsupported project version. Open read-only to inspect it."
            }
        })
    }
}

impl std::error::Error for AdoptionError {}

impl From<Reason> for AdoptionError {
    fn from(reason: Reason) -> Self {
        Self::Codec(reason)
    }
}

impl From<Preview> for PreviewRecord {
    fn from(value: Preview) -> Self {
        let Preview {
            directory,
            manifest,
            proposed,
            changes,
            collisions,
        } = value;
        Self {
            directory,
            manifest,
            proposed,
            changes,
            collisions,
        }
    }
}

impl From<Consent> for ConsentRecord {
    fn from(value: Consent) -> Self {
        let Consent {
            preview,
            grants,
            create_manifest,
        } = value;
        Self {
            preview,
            grants,
            create_manifest,
        }
    }
}

macro_rules! object_ids {
    ($($name:ident),+) => {$(
        impl $name {
            pub fn object_id(&self, limit: usize, depth: usize) -> Result<[u8; 32], Reason> {
                Ok(*ObjectType::BLOB.id_of(&self.encode(limit, depth)?).as_bytes())
            }
        }
    )+};
}
object_ids!(
    DirectoryIdentity,
    PreviewRecord,
    ConsentRecord,
    ProjectManifest
);

/// Result of inspecting the received handle on the daemon. Never decoded from a message.
pub enum DirectoryObservation {
    Missing,
    Other,
    Unavailable,
    Directory(DirectoryIdentity),
}

impl DirectoryObservation {
    /// Check a fresh observation against the retained ID, if reopening for use.
    pub fn check(
        self,
        peer_approved: bool,
        retained: Option<[u8; 32]>,
        limit: usize,
        depth: usize,
    ) -> Result<DirectoryIdentity, AdoptionError> {
        if !peer_approved {
            return Err(AdoptionError::Denied);
        }
        let identity = match self {
            Self::Missing => return Err(AdoptionError::HandleRequired),
            Self::Other => return Err(AdoptionError::NonDirectory),
            Self::Unavailable => return Err(AdoptionError::IdentityUnavailable),
            Self::Directory(id) => id,
        };
        if let Some(expected) = retained
            && identity.object_id(limit, depth)? != expected
        {
            return Err(AdoptionError::DirectoryChanged);
        }
        Ok(identity)
    }
}

impl ConsentRecord {
    /// Additional check for creating a manifest after verifying the approval.
    pub fn check_creation(&self) -> Result<(), AdoptionError> {
        if !self.create_manifest {
            return Err(AdoptionError::ConsentRequired);
        }
        Ok(())
    }

    /// Compare with an already approved consent ID. No authority is issued.
    pub fn check_approval(
        &self,
        preview: &PreviewRecord,
        observed: &DirectoryIdentity,
        live: &DirectoryGrant,
        approved: &[u8; 32],
        limit: usize,
        depth: usize,
    ) -> Result<(), AdoptionError> {
        if live.identity != observed.object_id(limit, depth)?
            || preview.directory.identity != live.identity
        {
            return Err(AdoptionError::DirectoryChanged);
        }
        if preview.directory != *live {
            return Err(AdoptionError::GrantChanged);
        }
        if self.preview != preview.object_id(limit, depth)? {
            return Err(AdoptionError::PreviewChanged);
        }
        if self.object_id(limit, depth)? != *approved {
            return Err(AdoptionError::ConsentChanged);
        }
        Ok(())
    }
}

impl Binding {
    /// At adoption, check the binding against the approved preview and current manifest.
    pub fn check_references(
        &self,
        preview: &PreviewRecord,
        approved: &[u8; 32],
        manifest: &ProjectManifest,
        limit: usize,
        depth: usize,
    ) -> Result<(), AdoptionError> {
        if self.consent != *approved {
            return Err(AdoptionError::ConsentChanged);
        }
        if self.directory != preview.directory
            || self.project != preview.proposed
            || self.project.uuid != manifest.uuid
            || self.revision != manifest.revision
            || preview.manifest.is_some_and(|id| id != self.manifest)
            || self.manifest != manifest.object_id(limit, depth)?
        {
            return Err(AdoptionError::BindingChanged);
        }
        Ok(())
    }
}

impl ProjectManifest {
    /// Decode a complete file. The caller still checks features, references and collisions.
    pub fn decode_file(bytes: &[u8], limit: usize, depth: usize) -> Result<Self, AdoptionError> {
        Self::decode(bytes, limit, depth).map_err(|e| match e {
            Reason::Version => AdoptionError::UnsupportedManifest,
            _ => AdoptionError::InvalidManifest,
        })
    }
}
