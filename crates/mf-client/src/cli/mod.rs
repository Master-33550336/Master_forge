//! Command-line adapter for the local service.
mod start;
use std::{ffi::OsString, path::PathBuf};

fn parse(args: impl IntoIterator<Item = OsString>) -> Result<(PathBuf, bool, bool), &'static str> {
    let usage = "Expected a command and a private service directory. Usage: mf start|negotiate DATA_DIRECTORY [--json]";
    let mut args = args.into_iter();
    let (Some(command), Some(folder), option, None) =
        (args.next(), args.next(), args.next(), args.next())
    else {
        return Err(usage);
    };
    if (command != "negotiate" && command != "start")
        || folder.is_empty()
        || option.as_ref().is_some_and(|o| o != "--json")
    {
        return Err(usage);
    }
    Ok((folder.into(), option.is_some(), command == "start"))
}

pub fn run(args: impl IntoIterator<Item = OsString>) -> Result<String, String> {
    let (folder, json, launch) = parse(args)?;
    if launch {
        let pid = start::start(&folder).map_err(|error| {
            let message = format!("Service startup failed. {error}. Check the service installation and data directory.");
            if json { serde_json::json!({"error":message}).to_string() } else { message }
        })?;
        return Ok(if json {
            serde_json::json!({"pid":pid}).to_string()
        } else {
            format!("Service ready (PID {pid})")
        });
    }
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| {
            format!("Cannot start the client. Check available resources and retry. {e}")
        })?;
    let features = runtime
        .block_on(crate::transport::negotiate(&folder))
        .map_err(|e| {
            let message = format!(
                "Negotiation failed. {e}. Check the service directory and restart the client."
            );
            if json {
                serde_json::json!({"error":message}).to_string()
            } else {
                message
            }
        })?;
    let version = mf_types::VERSION;
    Ok(if json {
        serde_json::json!({"version":version,"features":features}).to_string()
    } else if features.is_empty() {
        format!("Protocol version {version}")
    } else {
        format!("Protocol version {version}\nFeatures {features:?}")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arguments_are_explicit() {
        for args in [
            vec![],
            vec!["negotiate"],
            vec!["unknown", "data"],
            vec!["negotiate", "data", "--other"],
        ] {
            assert!(parse(args.into_iter().map(std::ffi::OsString::from)).is_err());
        }
        let (_, json, _) =
            parse(["negotiate", "data", "--json"].map(std::ffi::OsString::from)).unwrap();
        assert!(json);
    }
}
