//! Local service commands. A watch prints each confirmed event immediately.
mod start;
use mf_types::{Amount, Intent, ObjectId, ProjectId, RequestId, RevisionId, VERSION};
use mf_wire::{
    Message,
    service::{COMMANDS, Method},
};
use serde_json::json;
use std::{
    ffi::OsString,
    io::{self, Write},
    path::PathBuf,
};

const USAGE: &str = "Unknown command or arguments. Usage: mf start|negotiate DATA_DIRECTORY, mf submit DATA_DIRECTORY PROJECT REQUEST IF_MATCH OBJECT_HEX UNIT MANTISSA EXPONENT, mf watch DATA_DIRECTORY PROJECT INCARNATION AFTER_SEQ, or mf get-view DATA_DIRECTORY PROJECT VIEWPORT PAGE [INCARNATION AFTER_SEQ MAX_ITEMS MAX_BYTES]. Append --json for JSON output.";

enum Action {
    Start,
    Negotiate,
    Call(Box<Message>),
}

fn number<T: std::str::FromStr>(value: &str, name: &str) -> Result<T, String> {
    value
        .parse()
        .map_err(|_| format!("Invalid {name}. Supply an integer in range."))
}

fn parse(args: impl IntoIterator<Item = OsString>) -> Result<(PathBuf, bool, Action), String> {
    let mut args = args.into_iter();
    let command = args.next().ok_or(USAGE)?;
    let folder = args
        .next()
        .filter(|f| !f.is_empty() && f != "--json")
        .ok_or(USAGE)?;
    let mut fields = args
        .map(|a| a.into_string().map_err(|_| USAGE))
        .collect::<Result<Vec<_>, _>>()?;
    let json = fields.last().is_some_and(|s| s == "--json");
    if json {
        fields.pop();
    }
    if command == "start" && fields.is_empty() {
        return Ok((folder.into(), json, Action::Start));
    }
    let descriptor = COMMANDS.iter().find(|d| command == d.verb).ok_or(USAGE)?;
    let action = match (descriptor.method, fields.as_slice()) {
        (Method::Negotiate, []) => Action::Negotiate,
        (Method::Watch, [p, i, s]) => Action::Call(Box::new(Message::Watch {
            project: ProjectId::from_raw(number(p, "project")?),
            incarnation: number(i, "incarnation")?,
            after_seq: number(s, "sequence")?,
        })),
        (Method::GetView, [p, v, n, i, s, count, bytes]) => {
            use mf_types::records::{PageRequest, ViewCursor};
            let page = PageRequest {
                cursor: ViewCursor {
                    project: number(p, "project")?,
                    incarnation: number(i, "incarnation")?,
                    after_seq: number(s, "sequence")?,
                },
                viewport: mf_wire::service::registered_viewport(number(v, "viewport")?)?,
                page: number(n, "page")?,
                max_items: number(count, "max_items")?,
                max_bytes: number(bytes, "max_bytes")?,
            };
            if page.max_items == 0 || page.max_bytes == 0 {
                return Err(
                    "Page limits must be positive. Increase max_items or max_bytes.".into(),
                );
            }
            Action::Call(Box::new(Message::Canonical(
                page.encode(
                    mf_wire::service::Limits::default().frame_bytes as usize,
                    mf_wire::MAX_DEPTH - 1,
                )
                .map_err(|e| e.to_string())?,
            )))
        }
        (Method::GetView, [p, v, n]) => Action::Call(Box::new(Message::GetView {
            project: ProjectId::from_raw(number(p, "project")?),
            viewport: mf_wire::service::registered_viewport(number(v, "viewport")?)?,
            page: number(n, "page")?,
        })),
        (Method::Submit, [p, r, h, o, u, m, e]) => {
            let unit = match u.as_str() {
                "bytes" => 1,
                "tokens" => 2,
                "joules" => 3,
                "seconds" => 4,
                _ => return Err(mf_types::Reason::Unit.to_string()),
            };
            let object = (o.len() == 64)
                .then(|| crate::builder::unhex(o))
                .flatten()
                .and_then(|v| v.try_into().ok())
                .ok_or("Invalid object ID. Supply exactly 64 hexadecimal digits.")?;
            Action::Call(Box::new(Message::Submit(Intent {
                project: ProjectId::from_raw(number(p, "project")?),
                request: RequestId::from_raw(number(r, "request ID")?),
                if_match: RevisionId::from_raw(number(h, "expected revision")?),
                object: ObjectId::from_bytes(object),
                amount: Amount::from_parts(unit, number(m, "mantissa")?, number(e, "exponent")?)
                    .map_err(|e| e.to_string())?,
            })))
        }
        _ => return Err(USAGE.into()),
    };
    Ok((folder.into(), json, action))
}

fn render(message: &Message, json: bool) -> String {
    match message {
        Message::Features(features) if json => {
            json!({"version":VERSION,"features":features}).to_string()
        }
        Message::Features(features) if features.is_empty() => format!("Protocol version {VERSION}"),
        Message::Features(features) => format!("Protocol version {VERSION}\nFeatures {features:?}"),
        Message::Receipt(record) => {
            let r = record.read();
            let (project, request, revision, object) = (
                r.project().raw(),
                r.request().raw(),
                r.revision().raw(),
                r.object().to_hex(),
            );
            if json {
                json!({"project":project,"request":request.to_string(),"revision":revision,"object":object}).to_string()
            } else {
                format!(
                    "Project {project}, request {request}, revision {revision}, object {object}"
                )
            }
        }
        Message::Canonical(bytes) => {
            let (page, resync) = crate::transport::page_reply(bytes).expect("verified view reply");
            let r = page.request;
            let ids: Vec<_> = page
                .objects
                .into_iter()
                .map(|id| ObjectId::from_bytes(id).to_hex())
                .collect();
            if json {
                json!({"resync":resync,"project":r.cursor.project,"incarnation":r.cursor.incarnation,"watermark":page.watermark,"viewport":r.viewport,"page":r.page,"max_items":r.max_items,"max_bytes":r.max_bytes,"next":page.next,"objects":ids}).to_string()
            } else {
                let mut lines = vec![];
                if resync {
                    lines.push("Start again from this snapshot.".to_owned());
                }
                lines.push(format!(
                    "Project {}, catalog {}, watermark {}, page {}",
                    r.cursor.project, r.cursor.incarnation, page.watermark, r.page
                ));
                lines.extend(ids);
                if let Some(next) = page.next {
                    lines.push(format!(
                        "Next page {next}, max_items {}, max_bytes {}",
                        r.max_items, r.max_bytes
                    ));
                }
                lines.join("\n")
            }
        }
        Message::Summary { objects, watermark } => {
            let ids: Vec<_> = objects.iter().map(ObjectId::to_hex).collect();
            if json {
                json!({"watermark":watermark,"objects":ids}).to_string()
            } else {
                std::iter::once(format!("Watermark {watermark}"))
                    .chain(ids)
                    .collect::<Vec<_>>()
                    .join("\n")
            }
        }
        Message::Event {
            project,
            incarnation,
            sequence,
            detail,
        } => {
            let project = project.raw();
            if json {
                json!({"project":project,"incarnation":incarnation,"sequence":sequence,"detail":detail}).to_string()
            } else {
                format!(
                    "Project {project}, catalog {incarnation}, sequence {sequence}  {}",
                    detail.escape_debug()
                )
            }
        }
        _ => unreachable!("transport checked the response type"),
    }
}

pub fn run(args: impl IntoIterator<Item = OsString>, out: &mut impl Write) -> Result<(), String> {
    let args: Vec<_> = args.into_iter().collect();
    let json = args.last().is_some_and(|v| v == "--json");
    execute(args, out).map_err(|error| {
        if json {
            json!({"error":error}).to_string()
        } else {
            error
        }
    })
}

fn execute(args: Vec<OsString>, out: &mut impl Write) -> Result<(), String> {
    let (folder, json, action) = parse(args)?;
    let mut print = |line: String| -> io::Result<()> {
        writeln!(out, "{line}")?;
        out.flush()
    };
    if matches!(action, Action::Start) {
        let pid = start::start(&folder).map_err(|error|
            format!("Service startup failed. {error}. Check the service installation and data directory."))?;
        let line = if json {
            json!({"pid":pid}).to_string()
        } else {
            format!("Service ready (PID {pid})")
        };
        return print(line)
            .map_err(|e| format!("Service {pid} started but output failed. Check stdout. {e}"));
    }
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| {
            format!("Cannot start the client. Check available resources and retry. {e}")
        })?;
    let result = runtime.block_on(async {
        match action {
            Action::Negotiate => {
                let features = crate::transport::negotiate(&folder).await?;
                print(render(&Message::Features(features), json))?;
                Ok(())
            }
            Action::Call(request) => {
                crate::transport::call(&folder, *request, |reply| print(render(reply, json))).await
            }
            Action::Start => unreachable!(),
        }
    });
    result.map_err(|error| {
        format!("Local request failed. {error}. Check the service directory and available features. Resume from the last confirmed sequence or retry with the same request ID.")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_project_listing_is_registered() {
        assert!(parse(["get-view", "data", "1", "0", "1"].map(OsString::from)).is_ok());
        for id in ["1", "18446744073709551615"] {
            let args = ["get-view", "data", "1", id, "0"];
            let plain = run(args.map(OsString::from), &mut vec![]).unwrap_err();
            assert!(plain.contains("unknown viewport"));
            let json = run(
                args.into_iter().chain(["--json"]).map(OsString::from),
                &mut vec![],
            )
            .unwrap_err();
            assert_eq!(
                serde_json::from_str::<serde_json::Value>(&json).unwrap()["error"],
                plain
            );
        }
    }

    #[test]
    fn arguments_are_explicit() {
        for args in [
            vec![],
            vec!["negotiate"],
            vec!["unknown", "data"],
            vec!["negotiate", "data", "--other"],
            vec!["start", "--json"],
            vec!["watch", "data", "1", "2", "-1"],
            vec!["get-view", "data", "1", "2", "3", "4"],
            vec!["submit", "data", "1", "2", "3", "ff", "bytes", "1", "0"],
        ] {
            assert!(parse(args.into_iter().map(std::ffi::OsString::from)).is_err());
        }
        let (_, json, _) =
            parse(["negotiate", "data", "--json"].map(std::ffi::OsString::from)).unwrap();
        assert!(json);
    }

    #[test]
    fn invalid_input_in_json_mode_is_always_json() {
        let error = run(["unknown", "--json"].map(OsString::from), &mut vec![]).unwrap_err();
        assert!(
            serde_json::from_str::<serde_json::Value>(&error).unwrap()["error"]
                .as_str()
                .unwrap()
                .contains("Usage")
        );
    }

    #[test]
    fn pages_and_events_keep_identity_and_watermark_in_both_modes() {
        let event = Message::Event {
            project: ProjectId::from_raw(9),
            incarnation: 4,
            sequence: 17,
            detail: "revision\nsecond".into(),
        };
        assert_eq!(
            render(&event, false),
            r"Project 9, catalog 4, sequence 17  revision\nsecond"
        );
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&render(&event, true)).unwrap(),
            json!({"project":9,"incarnation":4,"sequence":17,"detail":"revision\nsecond"})
        );
        let view = Message::Summary {
            objects: vec![ObjectId::from_bytes([5; 32])],
            watermark: 18,
        };
        assert_eq!(
            render(&view, false),
            format!("Watermark 18\n{}", "05".repeat(32))
        );
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&render(&view, true)).unwrap(),
            json!({"objects":["05".repeat(32)],"watermark":18})
        );
    }
    #[test]
    fn versioned_pages_and_resync_keep_the_cursor() {
        use mf_types::records::{BoundedPage, PageRequest, Resync, ViewCursor};
        let (_, _, Action::Call(request)) =
            parse(["get-view", "dir", "7", "0", "0", "2", "10", "1", "4096"].map(OsString::from))
                .unwrap()
        else {
            panic!()
        };
        let Message::Canonical(bytes) = request.as_ref() else {
            panic!()
        };
        let page = PageRequest::decode(bytes, 4096, 32).unwrap();
        assert_eq!(
            page.cursor,
            ViewCursor {
                project: 7,
                incarnation: 2,
                after_seq: 10
            }
        );
        let snapshot = BoundedPage {
            request: page.clone(),
            objects: vec![[9; 32]],
            watermark: 10,
            next: Some(1),
        };
        let reply = Message::Canonical(snapshot.encode(4096, 32).unwrap());
        assert!(render(&reply, false).contains("10"));
        let data: serde_json::Value = serde_json::from_str(&render(&reply, true)).unwrap();
        assert_eq!(data["next"], 1);
        let resync = Resync {
            resume: page.cursor,
            snapshot,
        };
        let reply = Message::Canonical(resync.encode(4096, 32).unwrap());
        assert!(render(&reply, false).contains("Start again"));
        let data: serde_json::Value = serde_json::from_str(&render(&reply, true)).unwrap();
        assert_eq!(data["resync"], true);
        assert_eq!(data["incarnation"], 2);
    }
}
