//! Public practice values. No trainer, evaluator or protected claim.
use super::*;
use mf_types::records::{
    ObservationView, PredictionValue, StepInput, VisibleInput, VisitSource, WindowInput,
};

fn value(word: u8) -> PredictionValue {
    PredictionValue {
        type_id: [1; 32],
        shape: vec![1],
        words: Box::new([word]),
    }
}

fn permission(mode: PredictionMode) -> Permission {
    let step = || {
        Box::new(StepInput {
            frame: value(7),
            carry: vec![value(3), value(4)],
            parameters: vec![value(1)],
            constants: vec![value(2)],
        })
    };
    let input = match &mode {
        PredictionMode::S => PredictInput::S(step()),
        PredictionMode::WScan => PredictInput::WScan(step()),
        PredictionMode::WParallel => PredictInput::WParallel(Box::new(WindowInput {
            prefix: NonEmpty(vec![value(7)]),
            prior: vec![],
            context: vec![],
            parameters: vec![],
            constants: vec![],
        })),
        PredictionMode::O(_) => PredictInput::O(Box::new(VisibleInput {
            views: NonEmpty(vec![value(7)]),
            public_mask: Some(value(1)),
            pairing: None,
            parameters: vec![],
            constants: vec![],
        })),
    };
    Permission {
        plan: PredictionPlan {
            mode,
            route: [1; 32],
            objective: [2; 32],
            controls: vec![],
        },
        binding: Binding {
            trajectory: [3; 32],
            attempt: 1,
            epoch: 2,
            generation: 3,
            visit: Visit {
                root: [4; 32],
                path: vec![],
                source: VisitSource::Parameter,
                site: 1,
                port: 1,
                estimator_port: None,
                draw: None,
            },
            lane: 2,
            inputs: NonEmpty(vec![InputSlice {
                manifest: [5; 32],
                record: 3,
                start: 0,
                end: 1,
            }]),
            predecessor: [6; 32],
            targets: [7; 32],
            states: 2,
        },
        values: Predict { input },
    }
}

#[derive(Default)]
struct Practice {
    refusals: Vec<Reason>,
    expired: bool,
    proven: bool,
    withdraw_after_proof: bool,
}
impl Authority for Practice {
    fn current(&mut self, _: &Permission) -> bool {
        !self.expired
    }
    fn parallel_proven(&mut self, _: &Permission) -> bool {
        self.expired |= self.withdraw_after_proof;
        self.proven
    }
    fn refused(&mut self, why: Reason) {
        self.refusals.push(why);
    }
}

fn modes() -> [PredictionMode; 4] {
    [
        PredictionMode::S,
        PredictionMode::WScan,
        PredictionMode::WParallel,
        PredictionMode::O(Box::new(ObservationView::Masked)),
    ]
}

#[test]
fn exact_views_only_and_one_private_record_per_refusal() {
    for mode in modes() {
        let permit = permission(mode);
        let slice = permit.binding.inputs.0[0].clone();
        let mut service = Practice {
            proven: true,
            ..Practice::default()
        };
        let reader = Reader {
            limit: 4096,
            depth: 16,
        };
        let view = reader
            .predict(&mut service, &permit, &permit, &[Read::Span(slice.clone())])
            .unwrap();
        assert_eq!(view, permit.values);
        assert!(service.refusals.is_empty());
        // A load of both lanes still reads the second lane even when discarded.
        let mut overlap = slice.clone();
        overlap.end = 2;
        let mut future = overlap.clone();
        future.start = 1;
        for wrong in [
            Read::Span(overlap),
            Read::Span(future),
            Read::ExtraView,
            Read::SharedPage,
            Read::GeneratorKey,
            Read::FreeIndex,
            Read::UnknownBounds,
            Read::FutureTransform,
            Read::Alias,
            Read::Query,
        ] {
            let before = service.refusals.len();
            assert_eq!(
                reader.predict(
                    &mut service,
                    &permit,
                    &permit,
                    &[Read::Span(slice.clone()), wrong]
                ),
                Err(Refused)
            );
            assert_eq!(service.refusals.len(), before + 1);
        }
        for alter in 0..9 {
            let mut actual = permit.clone();
            match alter {
                0 => actual.binding.lane += 1,
                1 => actual.binding.predecessor[0] ^= 1,
                2 => actual.binding.inputs.0[0].record += 1,
                3 => actual.binding.inputs.0[0].end += 1,
                4 => actual.plan.route[0] ^= 1,
                5 => actual.binding.visit.source = VisitSource::LocalDefinition,
                6 => actual.binding.epoch += 1,
                7 => actual.binding.generation += 1,
                _ => match &mut actual.values.input {
                    PredictInput::S(s) | PredictInput::WScan(s) => s.carry[0] = value(9),
                    PredictInput::O(o) => o.public_mask = Some(value(0)),
                    PredictInput::WParallel(w) => w.prefix.0.push(value(9)),
                },
            }
            let before = service.refusals.len();
            assert_eq!(
                reader.predict(&mut service, &permit, &actual, &[Read::Span(slice.clone())]),
                Err(Refused)
            );
            assert_eq!(service.refusals.len(), before + 1);
        }
        service.expired = true;
        assert_eq!(
            reader.predict(&mut service, &permit, &permit, &[Read::Span(slice)]),
            Err(Refused)
        );
        assert_eq!(service.refusals.len(), 20);
    }
}

#[test]
fn no_parallel_delivery_without_proof_or_when_the_copy_does_not_fit() {
    let permit = permission(PredictionMode::WParallel);
    let mut service = Practice::default();
    let reader = Reader {
        limit: 4096,
        depth: 16,
    };
    let reads = [Read::Span(permit.binding.inputs.0[0].clone())];
    assert_eq!(
        reader.predict(&mut service, &permit, &permit, &reads),
        Err(Refused)
    );
    service.proven = true;
    assert_eq!(
        reader.predict(&mut service, &permit, &permit, &[]),
        Err(Refused)
    );
    assert_eq!(
        Reader {
            limit: 1,
            depth: 16
        }
        .predict(&mut service, &permit, &permit, &reads),
        Err(Refused)
    );
    assert_eq!(service.refusals.len(), 3);
}

mod release;

fn single_load(change: impl FnOnce(&mut InputSlice)) {
    let mut permit = permission(PredictionMode::S);
    let span = &mut permit.binding.inputs.0[0];
    span.start = 2;
    span.end = 3;
    let mut load = span.clone();
    let reader = Reader {
        limit: 4096,
        depth: 16,
    };
    let mut service = Practice::default();
    reader
        .predict(&mut service, &permit, &permit, &[Read::Span(load.clone())])
        .unwrap();
    change(&mut load);
    assert_eq!(
        reader.predict(&mut service, &permit, &permit, &[Read::Span(load)]),
        Err(Refused)
    );
    assert_eq!(service.refusals, [Reason::Bounds]);
}

#[test]
fn a_single_load_from_another_manifest_is_refused_and_logged() {
    single_load(|s| s.manifest[0] ^= 1);
}

#[test]
fn a_single_load_from_another_record_is_refused_and_logged() {
    single_load(|s| s.record += 1);
}

#[test]
fn a_single_load_before_the_view_is_refused_and_logged() {
    single_load(|s| s.start -= 1);
}

#[test]
fn a_single_empty_load_is_refused_and_logged() {
    single_load(|s| s.end = s.start);
}

#[test]
fn withdrawal_during_the_parallel_check_stops_prediction_delivery() {
    let permit = permission(PredictionMode::WParallel);
    let reader = Reader {
        limit: 4096,
        depth: 16,
    };
    let mut service = Practice {
        proven: true,
        withdraw_after_proof: true,
        ..Default::default()
    };
    let load = Read::Span(permit.binding.inputs.0[0].clone());
    assert_eq!(
        reader.predict(&mut service, &permit, &permit, &[load]),
        Err(Refused)
    );
    assert!(service.expired);
    assert_eq!(service.refusals, [Reason::Authority]);
}
