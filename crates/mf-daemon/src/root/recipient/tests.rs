use super::*;
use mf_types::records::{EffectIntent, ProgramRef};

fn sample() -> (DeliveryAuthority, WorkerEffect) {
    let authority = DeliveryAuthority {
        request: [1; 32],
        execution: [2; 32],
        dispatcher: [3; 32],
        recipient: [4; 32],
        occurrence_map: [5; 32],
        program: ProgramRef {
            schedule_id: [6; 32],
            program_id: [7; 32],
        },
        inputs: [8; 32],
        attempt: 9,
        epoch: 10,
        fence: 11,
        lease: 12,
        reservation: 13,
        predecessor: [14; 32],
    };
    let effect = WorkerEffect {
        assignment: [15; 32],
        attempt: 9,
        sequence: 1,
        execution: authority.execution,
        fence: 11,
        role: EffectRole::Authoritative,
        intent: EffectIntent {
            mapping: authority.occurrence_map,
            request: authority.request,
            program: authority.program.clone(),
            invocation: [16; 32],
            visit: [17; 32],
            channel: "log".into(),
            position: 0,
            strict_predecessor: [18; 32],
            occurrence: [19; 32],
            payload: vec![1, 2, 3].into(),
        },
    };
    (authority, effect)
}

#[test]
fn private_log_commits_once_and_does_not_trust_worker_evidence() {
    let dir = crate::root::test_directory("private-log");
    let (authority, effect) = sample();
    let binding = Dispatcher {
        directory: &dir,
        authority: &authority,
        assignment: effect.assignment,
        sequence: 1,
        pending: &effect.intent,
        response: b"accepted",
    };
    for mutate in 0..12 {
        let mut other = effect.clone();
        match mutate {
            0 => other.role = EffectRole::Comparison,
            1 => other.intent.payload[0] ^= 1,
            2 => other.intent.visit[0] ^= 1,
            3 => other.intent.strict_predecessor[0] ^= 1,
            4 => other.intent.occurrence[0] ^= 1,
            5 => other.assignment[0] ^= 1,
            6 => other.fence -= 1,
            7 => other.execution[0] ^= 1,
            8 => other.attempt += 1,
            9 => other.sequence += 1,
            10 => other.intent.program.program_id[0] ^= 1,
            _ => other.intent.position += 1,
        }
        assert_eq!(binding.deliver(&other), Err(RecipientResult::Conflict));
    }
    let mut later = effect.clone();
    later.intent.position = 1;
    let gap = Dispatcher {
        pending: &later.intent,
        ..binding
    };
    assert_eq!(gap.deliver(&later), Err(RecipientResult::Gap));
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 0);
    let first = binding.deliver(&effect).unwrap();
    assert_eq!(first.intent, effect.intent);
    assert_eq!(
        first.result,
        RecipientResult::Confirmed(Box::new(Confirmation {
            contiguous_position: 0,
            response: b"accepted".to_vec().into(),
        }))
    );
    let reopened = Dispatcher {
        response: b"different",
        ..binding
    };
    assert_eq!(reopened.deliver(&effect).unwrap(), first);
    // Once confirmed, the same event cannot move to a new position.
    assert_eq!(gap.deliver(&later), Err(RecipientResult::Conflict));
    let mut future = later.clone();
    future.intent.position = 2;
    let moved = Dispatcher {
        pending: &future.intent,
        ..binding
    };
    assert_eq!(moved.deliver(&future), Err(RecipientResult::Conflict));
    future.intent.occurrence[0] ^= 1;
    let new_event = Dispatcher {
        pending: &future.intent,
        ..binding
    };
    assert_eq!(new_event.deliver(&future), Err(RecipientResult::Gap));
    future.intent.position = 0;
    let occupied = Dispatcher {
        pending: &future.intent,
        ..binding
    };
    assert_eq!(occupied.deliver(&future), Err(RecipientResult::Conflict));
    assert_eq!(reopened.deliver(&effect).unwrap(), first);
    let mut changed = effect.clone();
    changed.intent.payload[0] ^= 1;
    let conflict = Dispatcher {
        pending: &changed.intent,
        ..binding
    };
    assert_eq!(conflict.deliver(&changed), Err(RecipientResult::Conflict));
    let mut swapped = authority.clone();
    swapped.dispatcher[0] ^= 1;
    assert_eq!(
        Dispatcher {
            authority: &swapped,
            ..binding
        }
        .deliver(&effect),
        Err(RecipientResult::Conflict)
    );
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
    let path = fs::read_dir(&dir).unwrap().next().unwrap().unwrap().path();
    assert_eq!(
        fs::read(&path).unwrap(),
        first.encode(MAX_BYTES, MAX_DEPTH).unwrap()
    );
    fs::write(&path, b"partial").unwrap();
    assert_eq!(binding.deliver(&effect), Err(RecipientResult::Uncertain));
    assert_eq!(fs::read(&path).unwrap(), b"partial");
    fs::remove_dir_all(dir).unwrap();
}
