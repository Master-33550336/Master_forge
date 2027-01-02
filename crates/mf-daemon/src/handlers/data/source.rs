//! Immutable source metadata. Only the connector sees credentials or fetches
//! bytes. A matching descriptor alone cannot grant permission to read them.
use mf_types::records::{DataSource, Purpose};
use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceError {
    Changed,
    Licence,
    Purpose,
    Locality,
}

impl fmt::Display for SourceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Changed => "Source or rights changed. Register the current source again.",
            Self::Licence => "No licence was supplied. Inspect only until rights are recorded.",
            Self::Purpose => {
                "This purpose is not permitted. Use a purpose approved for this source."
            }
            Self::Locality => "Placement is outside the source grant. Select an approved location.",
        })
    }
}
impl std::error::Error for SourceError {}

/// JOIN: purpose binding in the composition root. These are current policy
/// inputs to the metadata check, never proof of a broker authorization.
pub struct Access<'a> {
    pub purpose_id: u64,
    pub purpose: &'a str,
    pub locality: [u8; 32],
}

pub struct RegisteredSource(DataSource);

/// Registration permits inspection even when rights are unknown. The current
/// descriptor comes from an independent observation by the trusted connector.
pub fn register_source(
    declared: DataSource,
    observed: &DataSource,
) -> Result<RegisteredSource, SourceError> {
    let source = RegisteredSource(declared);
    source.verify(observed)?;
    Ok(source)
}

impl RegisteredSource {
    pub fn descriptor(&self) -> &DataSource {
        &self.0
    }

    fn verify(&self, observed: &DataSource) -> Result<(), SourceError> {
        if &self.0 != observed {
            return Err(SourceError::Changed);
        }
        Ok(())
    }

    /// Recheck even on a cache hit. No use follows without a fresh grant.
    pub fn check(&self, observed: &DataSource, access: &Access<'_>) -> Result<(), SourceError> {
        self.verify(observed)?;
        if observed.licence.is_none() {
            return Err(SourceError::Licence);
        }
        if Purpose::text_for(access.purpose_id) != Ok(access.purpose)
            || observed
                .purposes
                .0
                .iter()
                .any(|p| Purpose::id_for(p).is_err())
            || !observed.purposes.0.iter().any(|p| p == access.purpose)
        {
            return Err(SourceError::Purpose);
        }
        if observed.locality != access.locality {
            return Err(SourceError::Locality);
        }
        Ok(())
    }
}
