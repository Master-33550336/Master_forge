//! Use the supervisor's original call sequence to check the attempt,
//! question, seed, complete output, byte count and reply object.
use super::*;
use mf_types::ObjectType;
use mf_wire::{Codec, Message, record::CallKind};

fn calls(commands: &Commands, attempt: u64) -> [Call; 2] {
    let input = ObjectType::BLOB.id_of(commands.input().as_bytes());
    [
        Call {
            attempt: Some(attempt),
            sequence: Some(1),
            kind: Some(CallKind::Load as i32),
            artifact: Some(input.as_bytes().to_vec()),
            ..Default::default()
        },
        Call {
            attempt: Some(attempt),
            sequence: Some(2),
            kind: Some(CallKind::Run as i32),
            seed: Some(0),
            repeats: Some(1),
            ..Default::default()
        },
    ]
}

fn reply_length(
    output: &Output,
    attempt: u64,
    calls: &[Call],
    budget: usize,
) -> Result<usize, SearchIssue> {
    if !output.matches_calls(attempt, calls) {
        return Err(SearchIssue::WrongReply);
    }
    let codec = Codec::new(mf_wire::MAX_BYTES, mf_wire::MAX_DEPTH, &[mf_wire::JOBS])
        .map_err(|_| SearchIssue::WrongReply)?;
    let mut stream = output.raw();
    while let Some(frame) = codec
        .receive(&mut stream)
        .map_err(|_| SearchIssue::WrongReply)?
    {
        match frame.body {
            Message::Capture(c)
                if c.refusal.is_none() && c.outputs.is_empty() && c.state.is_empty() => {}
            Message::Final(f) if f.outputs.len() == 1 && f.outputs[0].name() == "reply" => {
                let length = f.outputs[0].length();
                if length > budget as u64 {
                    return Err(SearchIssue::Budget(Meter::OutputBytes));
                }
                return Ok(length as usize);
            }
            _ => return Err(SearchIssue::WrongReply),
        }
    }
    Err(SearchIssue::WrongReply)
}

pub(super) fn solve(
    q: &Question<'_>,
    engine: Engine,
    limits: SearchLimits,
    attempts: &mut impl Iterator<Item = u64>,
    used: &mut BTreeSet<u64>,
    run: &mut impl FnMut(Engine, &Commands, &[Call; 2], Instant) -> Result<Output, SearchIssue>,
) -> Observation {
    limits.check_time()?;
    let commands = q
        .commands(engine, limits.command_bytes)
        .map_err(SearchIssue::Replay)?;
    let attempt = attempts
        .next()
        .filter(|&n| n != 0 && used.insert(n))
        .ok_or(SearchIssue::WrongReply)?;
    let calls = calls(&commands, attempt);
    limits.check_time()?;
    let mut output = run(engine, &commands, &calls, limits.deadline)?;
    limits.check_time()?;
    let budget = limits.reply_bytes.min(mf_wire::MAX_BYTES);
    let length = reply_length(&output, attempt, &calls, budget)?;
    let (_, staged) = output
        .staged("reply")
        .map_err(|_| SearchIssue::WrongReply)?;
    limits.check_time()?;
    let answer = q
        .read_stream(
            std::io::BufReader::new(staged),
            length,
            limits.enumeration_points,
            budget,
            mf_wire::MAX_PART_BYTES,
        )
        .map_err(SearchIssue::Replay)?;
    limits.check_time()?;
    match answer {
        Answer::Unknown(reason) => Err(match reason.as_deref() {
            Some("timeout") => SearchIssue::Timeout,
            Some(
                cause @ ("memout" | "out of memory" | "resourceout" | "resource limit exceeded"),
            ) => SearchIssue::SolverBudget(cause.to_owned()),
            _ => SearchIssue::SolverUnknown(reason),
        }),
        answer => Ok(answer),
    }
}
