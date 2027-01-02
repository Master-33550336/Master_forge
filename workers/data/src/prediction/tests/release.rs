//! Reopen against fixture commitments using no in-process reader history.
use super::*;
use mf_types::{ObjectId, ObjectType, records::Capture};

fn completed(p: &Permission) -> Capture {
    let b = &p.binding;
    Capture {
        trajectory: b.trajectory,
        attempt: b.attempt,
        epoch: b.epoch,
        generation: b.generation,
        visit: b.visit.clone(),
        lane: b.lane,
        inputs: b.inputs.clone(),
        predecessor: b.predecessor,
        targets: b.targets,
        prediction: [10; 32],
        next_states: vec![[11; 32], [12; 32]],
        call: [13; 32],
    }
}

fn id(c: &Capture) -> ObjectId {
    ObjectType::BLOB.id_of(&c.encode(4096, 16).unwrap())
}

#[derive(Default)]
struct Store {
    practice: Practice,
    calls: Vec<Capture>,
    stored: Vec<Capture>,
    linked: Vec<Binding>,
    releases: usize,
    withdraw_at_storage: bool,
    withdraw_at_copy: bool,
}
impl Authority for Store {
    fn current(&mut self, _: &Permission) -> bool {
        !self.practice.expired
    }
    fn parallel_proven(&mut self, _: &Permission) -> bool {
        true
    }
    fn refused(&mut self, why: Reason) {
        self.practice.refused(why);
    }
}
impl Commitments for Store {
    fn completed(&mut self, binding: &Binding) -> Option<Capture> {
        self.calls.iter().find(|c| c.lane == binding.lane).cloned()
    }
    fn stored(&mut self, key: ObjectId) -> Option<Capture> {
        self.practice.expired |= self.withdraw_at_storage;
        self.stored.iter().find(|c| id(c) == key).cloned()
    }
    fn sharing(&mut self, _: &Permission) -> Option<Vec<Binding>> {
        Some(self.linked.clone())
    }
    fn targets(&mut self, _: &Permission, _: ObjectId) -> Option<NonEmpty<PredictionValue>> {
        self.practice.expired |= self.withdraw_at_copy;
        self.releases += 1;
        Some(NonEmpty(vec![value(8)]))
    }
}
fn reopen() -> Reader {
    Reader {
        limit: 4096,
        depth: 16,
    }
}

#[test]
fn release_only_the_named_completed_call_with_both_stored_states() {
    for mode in modes() {
        let p = permission(mode);
        let c = completed(&p);
        let key = id(&c);
        let mut store = Store::default();
        store.linked.push(p.binding.clone());
        assert_eq!(reopen().loss(&mut store, &p, key), Err(Refused));
        store.calls.push(c.clone());
        assert_eq!(reopen().loss(&mut store, &p, key), Err(Refused));
        for change in 0..13 {
            let mut other = c.clone();
            match change {
                0 => other.trajectory[0] ^= 1,
                1 => other.attempt += 1,
                2 => other.epoch += 1,
                3 => other.generation += 1,
                4 => other.visit.source = VisitSource::LocalDefinition,
                5 => other.lane += 1,
                6 => other.inputs.0[0].record += 1,
                7 => other.predecessor[0] ^= 1,
                8 => other.prediction[0] ^= 1,
                9 => other.next_states.reverse(),
                10 => other.next_states.truncate(1),
                11 => other.targets[0] ^= 1,
                _ => other.call[0] ^= 1,
            }
            store.stored = vec![other.clone()];
            assert_eq!(reopen().loss(&mut store, &p, id(&other)), Err(Refused));
            if change < 8 || change == 10 || change == 11 {
                store.calls = vec![other.clone()];
                assert_eq!(reopen().loss(&mut store, &p, id(&other)), Err(Refused));
                store.calls = vec![c.clone()];
            }
        }
        store.stored = vec![c];
        store.practice.expired = true;
        assert_eq!(reopen().loss(&mut store, &p, key), Err(Refused));
        assert_eq!(store.practice.refusals.len(), 26);
        assert_eq!(store.releases, 0);
        store.practice.expired = false;
        let loss = reopen().loss(&mut store, &p, key).unwrap();
        assert_eq!(loss.capture, *key.as_bytes());
        assert_eq!(loss.target_views.0, vec![value(8)]);
        assert_eq!(store.releases, 1);
    }
}

#[test]
fn shared_target_waits_for_the_other_lane_after_reopen() {
    let p = permission(PredictionMode::O(Box::new(ObservationView::Paired)));
    let mut other = p.clone();
    other.binding.lane += 1;
    let c = completed(&p);
    let key = id(&c);
    let mut store = Store {
        calls: vec![c.clone(), completed(&other)],
        stored: vec![c],
        linked: vec![p.binding.clone(), other.binding.clone()],
        ..Store::default()
    };
    assert_eq!(reopen().loss(&mut store, &p, key), Err(Refused));
    assert_eq!(store.releases, 0);
    assert_eq!(store.practice.refusals.len(), 1);
    store.stored.push(completed(&other));
    assert!(reopen().loss(&mut store, &p, key).is_ok());
}

#[test]
fn each_prediction_sharing_a_target_has_its_own_state_ports() {
    let p = permission(PredictionMode::O(Box::new(ObservationView::Latent)));
    let mut other = p.clone();
    other.binding.lane += 1;
    other.binding.states = 1;
    let mut second = completed(&other);
    second.next_states.truncate(1);
    let c = completed(&p);
    let key = id(&c);
    let mut store = Store {
        calls: vec![c.clone(), second.clone()],
        stored: vec![c, second],
        linked: vec![p.binding.clone(), other.binding.clone()],
        ..Store::default()
    };
    assert!(reopen().loss(&mut store, &p, key).is_ok());
}

fn withdrawn_loss(mut store: Store, expected_copies: usize) {
    let permit = permission(PredictionMode::S);
    let capture = completed(&permit);
    let key = id(&capture);
    store.calls.push(capture.clone());
    store.stored.push(capture);
    assert_eq!(reopen().loss(&mut store, &permit, key), Err(Refused));
    assert!(store.practice.expired);
    assert_eq!(store.practice.refusals, [Reason::Authority]);
    assert_eq!(store.releases, expected_copies);
}

#[test]
fn withdrawal_at_storage_stops_the_target_read() {
    withdrawn_loss(
        Store {
            withdraw_at_storage: true,
            ..Default::default()
        },
        0,
    );
}

#[test]
fn withdrawal_during_target_copy_stops_loss_delivery() {
    withdrawn_loss(
        Store {
            withdraw_at_copy: true,
            ..Default::default()
        },
        1,
    );
}
