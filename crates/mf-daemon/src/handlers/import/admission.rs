//! Admission before staging and before accepting a worker's packed weight.
use mf_platform::{
    store::record::{Error, check_layout},
    supervisor::{self, JobManifest, PlacementRequest, Refused, UsageReport},
};
use std::io;

#[derive(Debug)]
pub enum ImportError {
    Placement(Refused),
    Launch(io::Error),
}

/// The trusted controller supplies the placement and lease. Do not request
/// handles or materialize an artifact for a refused placement.
pub fn run_import(
    request: PlacementRequest,
    lease: u64,
    prepare: impl FnOnce() -> io::Result<JobManifest>,
) -> Result<UsageReport, ImportError> {
    let placed = supervisor::place(request).map_err(ImportError::Placement)?;
    let job = prepare().map_err(ImportError::Launch)?;
    supervisor::run(job, placed, lease).map_err(ImportError::Launch)
}

/// Apply the store's ordered checks, then bind the validated layout to the
/// actual U8 tensor name. The store checks the encoding but has no file name.
pub fn check_packed(port: &str, record: &[u8], stored: &[u8]) -> Result<(), Error> {
    check_layout(record, stored)?;
    // The validated header is followed by the port length (one or two
    // base-128 bytes for the storage limit of 1024), then the UTF-8 bytes.
    let fields = &record[b"\x12mf-packed-layout/1".len()..];
    let (length, data) = if fields[0] < 128 {
        (usize::from(fields[0]), &fields[1..])
    } else {
        (
            usize::from(fields[0] & 127) | (usize::from(fields[1]) << 7),
            &fields[2..],
        )
    };
    if data.get(..length) != Some(port.as_bytes()) {
        return Err(Error::Layout("record"));
    }
    Ok(())
}
