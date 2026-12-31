//! The producer supplies one codec, independently of the types in a design.
//! An admitted legacy design keeps its original lock and segment.
use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Codec {
    Boundary1,
    Se3,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pin(Codec);
impl Pin {
    /// The optional field is specifically the air-se/3 schema. Legacy
    /// segment locks are still checked by the legacy segment reader.
    pub fn new(profile: &str, se3_schema: Option<Digest>, codec: Codec) -> Result<Self> {
        match profile {
            "air-se/2" if se3_schema.is_none() && codec == Codec::Boundary1 => Ok(Self(codec)),
            PROFILE if codec == Codec::Se3 => {
                if se3_schema.as_ref() != Some(schema()) {
                    return Err(error("ProfileUnknown", "schema"));
                }
                Ok(Self(codec))
            }
            _ => Err(error("ProfileUnknown", "profile")),
        }
    }
    pub fn profile(self) -> &'static str {
        match self.0 {
            Codec::Boundary1 => "air-se/2",
            Codec::Se3 => PROFILE,
        }
    }
    pub fn check_lock(self, producers: &[Self]) -> Result<()> {
        if producers != [self] {
            return Err(error("ProfileUnknown", "profile"));
        }
        Ok(())
    }
    /// Publishing under this profile remains disabled until the independent
    /// comparison and an explicit change of write policy.
    pub fn authorize_write(self) -> Result<()> {
        match self.0 {
            Codec::Boundary1 => Ok(()),
            Codec::Se3 => Err(error("Unsupported", "air-se/3 writes are off")),
        }
    }
}
