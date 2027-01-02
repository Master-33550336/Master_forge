use mf_data::order::{
    Boundary, Bounds, Component, Curriculum, OrderCursor, OrderLinks, OrderProgram, OrderRecord,
    Permutation, Reset, Segment, SegmentApproval, Stage, Tail, Unit, Window,
};
use mf_types::{
    ObjectId, ObjectType,
    records::{ComponentPopulation, Occurrence, PopulationEntry},
};

const LIMIT: usize = 8192;
fn id(n: u8) -> ObjectId {
    ObjectId::from_bytes([n; 32])
}
fn pool(indices: &[u64]) -> ComponentPopulation {
    ComponentPopulation {
        population: (0..10)
            .map(|ordinal| PopulationEntry {
                manifest: [1; 32],
                occurrence: Occurrence {
                    revision: [2; 32],
                    split: "train".into(),
                    ordinal,
                },
                start: 0,
            })
            .collect(),
        index_table: indices.to_vec(),
    }
}
fn component(p: &ComponentPopulation) -> Component {
    let bytes = p.encode(LIMIT, 8).unwrap();
    Component {
        identity: bytes.identity(),
        index_table: ObjectType::BLOB.id_of(&bytes.index_table),
        units: p.index_table.len() as u64,
    }
}
struct Plan {
    program: OrderRecord,
    curriculum: OrderRecord,
    chain: Vec<OrderRecord>,
    approvals: Vec<SegmentApproval>,
    cursor: OrderRecord,
}
impl Plan {
    fn new(pools: &[ComponentPopulation], weights: Vec<u64>, permutation: Permutation) -> Self {
        let program = OrderRecord::Program(OrderProgram {
            manifests: vec![id(1)],
            unit: Unit::WholeRecord,
            reset: Reset::PerUnit,
            permutation,
            bounds: Bounds {
                max_weight: 1 << 61,
                max_units: 3,
                max_sort_bytes: 120,
            },
            planned_updates: 24,
        });
        let order = program.id(LIMIT).unwrap();
        let segment = OrderRecord::Segment(Segment {
            program: order,
            index: 0,
            predecessor: None,
            plan_revision: 0,
            decision: None,
            branch: 0,
            predecessor_cut: None,
            boundary: 0,
            components: pools.iter().map(component).collect(),
            stages: vec![Stage {
                start: 0,
                end: 24,
                batch: 1,
                weights,
            }],
            counters: vec![],
        });
        let segments = vec![segment.id(LIMIT).unwrap()];
        let curriculum = OrderRecord::Curriculum(Curriculum {
            order,
            segments: segments.clone(),
            rules: vec![id(3)],
        });
        let cursor = OrderRecord::Cursor(OrderCursor {
            program: order,
            chain: segments,
            seed: 11,
            boundary: Boundary::Zero,
            k: 0,
            i: 0,
            counters: (0..pools.len() as u64).map(|n| (n, 0, 0)).collect(),
            world: 3,
            carry: None,
        });
        Self {
            program,
            curriculum,
            chain: vec![segment],
            approvals: vec![],
            cursor,
        }
    }
    fn cursor(&mut self) -> &mut OrderCursor {
        let OrderRecord::Cursor(c) = &mut self.cursor else {
            panic!()
        };
        c
    }
    fn checked(&self) -> mf_data::order::VerifiedOrder<'_> {
        let OrderRecord::Curriculum(t) = &self.curriculum else {
            panic!()
        };
        let OrderRecord::Cursor(c) = &self.cursor else {
            panic!()
        };
        OrderLinks {
            order: t.order,
            initial: &t.segments,
            alternatives: &t.rules,
            approvals: &self.approvals,
            seed: c.seed,
            step_order: t.order,
            predecessor: Boundary::Zero,
            current_cut: id(5),
        }
        .verify(
            &self.program,
            &self.curriculum,
            &self.chain,
            &self.cursor,
            LIMIT,
        )
        .unwrap()
    }
    fn branch(&mut self, weights: Vec<u64>, decision: u8, consumed: [u64; 2]) {
        let OrderRecord::Segment(mut s) = self.chain[0].clone() else {
            panic!()
        };
        s.index = 1;
        s.boundary = 16;
        s.predecessor = Some(self.chain[0].id(LIMIT).unwrap());
        s.decision = Some(id(decision));
        s.predecessor_cut = Some(id(6));
        s.branch = u64::from(decision);
        s.stages[0].start = 16;
        s.stages[0].weights = weights;
        s.counters = vec![(0, 8), (1, 8)];
        let segment = OrderRecord::Segment(s);
        let c = self.cursor();
        c.chain.push(segment.id(LIMIT).unwrap());
        c.k = consumed.iter().sum();
        c.i = c.k;
        c.counters = vec![(0, consumed[0], 0), (1, consumed[1], 0)];
        self.approvals.push(SegmentApproval {
            rule: id(3),
            segment: segment.id(LIMIT).unwrap(),
        });
        self.chain.push(segment);
    }
}

#[test]
fn shuffled_subset_at_every_restart_and_zero_weight_empty_pool() {
    let pools = [pool(&[3, 7, 9]), pool(&[])];
    let mut plan = Plan::new(&pools, vec![1, 0], Permutation::Shuffled);
    // SHA-256 over table positions, seed 11, component 0, passes 0..3.
    let expected = [7, 9, 3, 9, 7, 3, 7, 9, 3];
    for k in 0..=24 {
        let c = plan.cursor();
        c.k = k;
        c.i = k;
        c.counters[0] = (0, k / 3, k % 3);
        let order = plan.checked();
        assert_eq!(order.counts().collect::<Vec<_>>(), [k, 0]);
        let mut replay = order.replay(&pools, LIMIT, 8, 120).unwrap();
        for i in k..24 {
            let d = replay.draw().unwrap().unwrap();
            assert_eq!(
                (d.update, d.position, d.rank, d.component, d.pass, d.slot),
                (i, i, i % 3, 0, i / 3, i % 3)
            );
            assert_eq!(pools[0].index_table[d.table_position as usize], d.item);
            if i < 9 {
                assert_eq!(d.item, expected[i as usize]);
            }
        }
        assert!(replay.draw().unwrap().is_none());
    }
}
#[test]
fn replay_checks_every_binding_and_sort_quota() {
    let pools = [pool(&[3, 7, 9]), pool(&[2])];
    let plan = Plan::new(&pools, vec![1, 1], Permutation::Shuffled);
    let order = plan.checked();
    assert!(order.replay(&pools[..1], LIMIT, 8, 160).is_err());
    assert!(order.replay(&pools, 1, 8, 160).is_err());
    assert!(order.replay(&pools, LIMIT, 8, 159).is_err());
    assert!(order.replay(&pools, LIMIT, 8, 160).is_ok());
    let mut bad = pools.clone();
    bad[0].index_table[0] = 0;
    assert!(order.replay(&bad, LIMIT, 8, 160).is_err());
    bad[0].population[0].manifest = [55; 32];
    let wrong = Plan::new(&bad, vec![1, 1], Permutation::Sequential);
    assert!(wrong.checked().replay(&bad, LIMIT, 8, 0).is_err());
}
#[test]
fn comparison_clips_both_segments_and_ignores_branch_metadata() {
    let pools = [pool(&[1]), pool(&[2])];
    let plan = || Plan::new(&pools, vec![1, 1], Permutation::Sequential);
    let (mut a, mut b, mut c) = (plan(), plan(), plan());
    a.branch(vec![1, 1], 10, [12, 12]);
    b.branch(vec![3, 1], 11, [14, 10]);
    c.branch(vec![1, 1], 12, [12, 12]);
    c.cursor().seed = 14;
    let (a, b, c) = (a.checked(), b.checked(), c.checked());
    assert!(a.same_mixture(&b, 16, LIMIT).unwrap());
    assert!(!a.same_mixture(&b, 17, LIMIT).unwrap());
    assert!(!a.same_mixture(&b, 24, LIMIT).unwrap());
    assert!(a.same_mixture(&c, 24, LIMIT).unwrap());
    assert!(a.same_mixture(&c, 25, LIMIT).is_err());
    assert!(a.same_mixture(&c, 24, 1).is_err());
    let other = Plan::new(&pools, vec![5, 3], Permutation::Sequential);
    assert!(!a.same_mixture(&other.checked(), 0, LIMIT).unwrap());
    assert!(a.same_mixture(&other.checked(), 1, LIMIT).is_err());
    assert_eq!(a.mixture(0, 8).unwrap(), [0; 8]);
}
#[test]
fn windows_count_real_targets_without_walking_the_record() {
    let mut w = Window {
        length: 4,
        stride: 3,
        context: 2,
        horizon: 1,
        alignment: 1,
        scored: vec![0, 1, 2, 3],
        tail: Tail::Drop,
    };
    let starts = w.starts(10).unwrap();
    assert_eq!((starts.full, starts.eligible(), starts.excluded), (2, 2, 2));
    w.tail = Tail::Pad(99);
    let starts = w.starts(10).unwrap();
    assert_eq!((starts.full, starts.eligible(), starts.excluded), (2, 3, 1));
    assert_eq!(starts.iter().collect::<Vec<_>>(), [0, 3, 6]);
    w.scored = vec![1, 3];
    assert_eq!(w.starts(10).unwrap().eligible(), 2);
    assert_eq!(w.starts(0).unwrap().eligible(), 0);
    w.stride = 1;
    assert_eq!(w.starts(u64::MAX).unwrap().eligible(), u64::MAX - 4);
    w.horizon = u64::MAX;
    assert!(w.starts(10).is_err());
    w.stride = 0;
    assert!(w.starts(0).is_err());
}

impl Plan {
    fn edit(&mut self, index: usize, change: impl FnOnce(&mut Segment)) {
        let OrderRecord::Segment(s) = &mut self.chain[index] else {
            panic!()
        };
        change(s);
        let digest = self.chain[index].id(LIMIT).unwrap();
        self.cursor().chain[index] = digest;
        if index == 0 {
            let OrderRecord::Curriculum(c) = &mut self.curriculum else {
                panic!()
            };
            c.segments[0] = digest;
        } else {
            self.approvals[index - 1].segment = digest;
        }
    }
}
#[test]
fn reordered_ties_use_global_numbers_and_keep_consumption() {
    let pools = [pool(&[8]), pool(&[3]), pool(&[9])];
    let mut plan = Plan::new(&pools[..2], vec![1, 1], Permutation::Sequential);
    plan.branch(vec![1, 1], 4, [8, 8]);
    plan.edit(1, |s| {
        s.components = vec![
            component(&pools[1]),
            component(&pools[2]),
            component(&pools[0]),
        ];
        s.stages[0].weights.push(1);
    });
    plan.cursor().counters.push((2, 0, 0));
    let verified = plan.checked();
    let mut r = verified.replay(&pools, LIMIT, 8, 0).unwrap();
    for (number, pass, item) in [(0, 8, 8), (1, 8, 3), (2, 0, 9), (0, 9, 8)] {
        let d = r.draw().unwrap().unwrap();
        assert_eq!((d.component, d.pass, d.item), (number, pass, item));
    }
}

#[test]
fn stage_reset_and_sparse_rank_coverage_use_global_offsets() {
    let pools = [pool(&[1]), pool(&[2])];
    let mut plan = Plan::new(&pools, vec![1, 1], Permutation::Sequential);
    plan.edit(0, |s| {
        s.stages = vec![
            Stage {
                start: 0,
                end: 1,
                batch: 3,
                weights: vec![1, 1],
            },
            Stage {
                start: 1,
                end: 2,
                batch: 1,
                weights: vec![(1 << 61) - 1, 1 << 61],
            },
            Stage {
                start: 2,
                end: 24,
                batch: 2,
                weights: vec![1, 1],
            },
        ];
    });
    for world in [1, 2, 3, 5, u64::MAX] {
        let c = plan.cursor();
        c.world = world;
        let verified = plan.checked();
        let mut r = verified.replay(&pools, LIMIT, 8, 0).unwrap();
        for (position, (update, owner, remaining)) in [
            (0, 0, 3),
            (0, 1, 2),
            (0, 0, 1),
            (1, 1, 1),
            (2, 0, 2),
            (2, 1, 1),
        ]
        .into_iter()
        .enumerate()
        {
            let i = position as u64;
            assert!(r.remaining_for_rank(world).is_err());
            for rank in 0..world.min(7) {
                let n = (i..i + remaining).filter(|j| j % world == rank).count() as u64;
                assert_eq!(r.remaining_for_rank(rank).unwrap(), n);
            }
            let d = r.draw().unwrap().unwrap();
            assert_eq!((d.rank, d.update, d.component), (i % world, update, owner));
        }
    }
}

#[test]
fn wrong_segment_table_and_units_fail_even_if_the_chain_was_relinked() {
    let pools = [pool(&[3, 7, 9])];
    let mut plan = Plan::new(&pools, vec![1], Permutation::Sequential);
    plan.edit(0, |s| s.components[0].index_table = id(5));
    assert!(plan.checked().replay(&pools, LIMIT, 8, 0).is_err());
    plan.edit(0, |s| {
        s.components[0] = Component {
            units: 1,
            ..component(&pools[0])
        }
    });
    assert!(plan.checked().replay(&pools, LIMIT, 8, 0).is_err());
}

#[test]
fn a_later_stage_has_no_effect_until_its_first_update() {
    let pools = [pool(&[1]), pool(&[2])];
    let mut a = Plan::new(&pools, vec![1, 1], Permutation::Sequential);
    let mut b = Plan::new(&pools, vec![1, 1], Permutation::Sequential);
    a.branch(vec![1, 1], 4, [12, 12]);
    b.branch(vec![1, 1], 5, [13, 11]);
    b.edit(1, |s| {
        s.stages[0].end = 20;
        s.stages.push(Stage {
            start: 20,
            end: 24,
            batch: 1,
            weights: vec![3, 1],
        });
    });
    let (a, b) = (a.checked(), b.checked());
    assert!(a.same_mixture(&b, 19, LIMIT).unwrap());
    assert!(a.same_mixture(&b, 20, LIMIT).unwrap());
    assert!(!a.same_mixture(&b, 21, LIMIT).unwrap());
}

#[test]
fn shuffle_after_reordering_uses_the_original_number_and_pass() {
    let pools = [pool(&[1]), pool(&[3, 7, 9])];
    let mut plan = Plan::new(&pools, vec![1, 1], Permutation::Shuffled);
    plan.branch(vec![1, 0], 4, [8, 8]);
    plan.edit(1, |s| s.components.reverse());
    plan.cursor().counters[1] = (1, 2, 2);
    let order = plan.checked();
    let mut replay = order.replay(&pools, LIMIT, 8, 120).unwrap();
    // Component 1's last slot of pass 2, followed by passes 3 and 4.
    for item in [3, 3, 9, 7, 7, 3, 9] {
        let draw = replay.draw().unwrap().unwrap();
        assert_eq!((draw.component, draw.item), (1, item));
    }
}

#[test]
fn exact_lock_needs_both_verified_prefixes_same_seed_and_realized_chain() {
    use mf_data::order::{OrderLock, Playback};
    let pools = [pool(&[1]), pool(&[2])];
    let plan = || Plan::new(&pools, vec![1, 1], Permutation::Sequential);
    let (mut a, mut b, mut c) = (plan(), plan(), plan());
    a.branch(vec![1, 1], 10, [12, 12]);
    b.branch(vec![1, 1], 11, [12, 12]);
    c.branch(vec![1, 1], 10, [12, 12]);
    c.cursor().seed = 14;
    let (a, b, c) = (a.checked(), b.checked(), c.checked());
    let full = Playback::Snapshot {
        verified_through: 24,
    };
    let exact = OrderLock::Exact(full, full);
    a.check_lock(&a, 24, exact, LIMIT).unwrap();
    a.check_lock(&b, 16, exact, LIMIT).unwrap();
    assert!(a.check_lock(&b, 17, exact, LIMIT).is_err());
    assert!(a.check_lock(&c, 16, exact, LIMIT).is_err());
    a.check_lock(&c, 24, OrderLock::Distributional, LIMIT)
        .unwrap();
    for short in [
        Playback::Live,
        Playback::Snapshot {
            verified_through: 23,
        },
        Playback::ContinuedResharded { at: 16 },
    ] {
        for lock in [OrderLock::Exact(full, short), OrderLock::Exact(short, full)] {
            assert!(a.check_lock(&a, 24, lock, LIMIT).is_err());
        }
    }
}

#[test]
fn restore_binds_both_ids_and_reshards_only_a_compatible_suffix() {
    use mf_data::order::Playback;
    let pools = [pool(&[1]), pool(&[2])];
    let mut plan = Plan::new(&pools, vec![1, 1], Permutation::Sequential);
    plan.branch(vec![1, 1], 10, [9, 8]);
    let stored = plan.cursor.id(LIMIT).unwrap();
    let order = plan.checked();
    assert!(order.restore(id(4), stored, LIMIT).is_err());
    assert!(order.restore(id(5), id(4), LIMIT).is_err());
    let live = order.restore(id(5), stored, LIMIT).unwrap();
    let OrderRecord::Cursor(at) = &live else {
        panic!()
    };
    assert_eq!(at.boundary, Boundary::CommittedCut(id(5)));
    assert_eq!((at.k, at.i, at.world), (17, 17, 3));
    assert!(
        order
            .reshard(id(5), stored, 0, LIMIT, |_, _| panic!())
            .is_err()
    );
    assert!(
        order
            .reshard(id(5), stored, 2, LIMIT, |_, _| Err(
                mf_data::order::Error::Invalid("mapping")
            ))
            .is_err()
    );
    let (changed, status) = order
        .reshard(id(5), stored, 2, LIMIT, |old, world| {
            assert_eq!(old, at);
            assert_eq!(world, 2);
            Ok(old.carry)
        })
        .unwrap();
    assert_eq!(status, Playback::ContinuedResharded { at: 17 });
    let OrderRecord::Cursor(mut suffix) = changed else {
        panic!()
    };
    assert_eq!(suffix.world, 2);
    suffix.world = 3;
    assert_eq!(&suffix, at);
}

#[test]
fn a_new_segment_must_start_at_the_verified_cut_even_with_equal_counters() {
    let pools = [pool(&[1]), pool(&[2])];
    let mut plan = Plan::new(&pools, vec![1, 1], Permutation::Sequential);
    plan.branch(vec![1, 1], 10, [8, 8]);
    let mut proposal = plan.chain[1].clone();
    let original = plan.approvals[0];
    plan.edit(1, |s| s.predecessor_cut = Some(id(5)));
    plan.approvals.push(original);
    plan.chain.pop();
    plan.cursor().chain.pop();
    let order = plan.checked();
    // Both the request and segment name cut 6, but the verified cut is 5.
    assert!(order.activate(&proposal, id(6), LIMIT).is_err());
    let OrderRecord::Segment(s) = &mut proposal else {
        panic!()
    };
    s.predecessor_cut = Some(id(5));
    let OrderRecord::Cursor(after) = order.activate(&proposal, id(5), LIMIT).unwrap() else {
        panic!()
    };
    assert_eq!(after.boundary, Boundary::CommittedCut(id(5)));
    assert_eq!(after.chain.last(), Some(&proposal.id(LIMIT).unwrap()));
}

fn without_rules() -> Plan {
    let mut plan = Plan::new(
        &[pool(&[1]), pool(&[2])],
        vec![1, 1],
        Permutation::Sequential,
    );
    plan.branch(vec![1, 1], 10, [8, 8]);
    plan.edit(1, |s| s.predecessor_cut = Some(id(5)));
    let OrderRecord::Curriculum(c) = &mut plan.curriculum else {
        panic!()
    };
    c.rules.clear();
    plan
}

#[test]
fn no_branch_activation_without_an_approved_rule() {
    let mut plan = without_rules();
    let next = plan.chain.pop().unwrap();
    plan.cursor().chain.pop();
    assert!(plan.checked().activate(&next, id(5), LIMIT).is_err());
}

#[test]
fn no_branch_reopen_without_an_approved_rule() {
    let plan = without_rules();
    let OrderRecord::Curriculum(c) = &plan.curriculum else {
        panic!()
    };
    let links = OrderLinks {
        order: c.order,
        initial: &c.segments,
        alternatives: &[],
        approvals: &plan.approvals,
        seed: 11,
        step_order: c.order,
        predecessor: Boundary::Zero,
        current_cut: id(7),
    };
    assert!(
        links
            .verify(
                &plan.program,
                &plan.curriculum,
                &plan.chain,
                &plan.cursor,
                LIMIT
            )
            .is_err()
    );
}

#[test]
fn carried_windows_cannot_be_shuffled_between_steps() {
    let mut source = pool(&[0, 1, 2]);
    source.population.truncate(3);
    for (i, entry) in source.population.iter_mut().enumerate() {
        entry.occurrence.ordinal = 0;
        entry.start = i as u64;
    }
    let pools = [source];
    for permutation in [Permutation::Shuffled, Permutation::Sequential] {
        let mut plan = Plan::new(&pools, vec![1], permutation);
        let OrderRecord::Program(p) = &mut plan.program else {
            panic!()
        };
        p.reset = Reset::Carried;
        p.unit = Unit::Window(Window {
            length: 1,
            stride: 1,
            context: 0,
            horizon: 1,
            alignment: 1,
            scored: vec![0],
            tail: Tail::Drop,
        });
        let order = plan.program.id(LIMIT).unwrap();
        let OrderRecord::Curriculum(c) = &mut plan.curriculum else {
            panic!()
        };
        c.order = order;
        plan.cursor().program = order;
        plan.cursor().carry = Some(id(4));
        plan.edit(0, |s| s.program = order);
        let verified = plan.checked();
        let result = verified.replay(&pools, LIMIT, 8, 120);
        if permutation == Permutation::Shuffled {
            assert!(matches!(
                result,
                Err(mf_data::order::Error::Invalid(
                    "sequential order for units sharing carried state"
                ))
            ));
        } else {
            let mut replay = result.unwrap();
            let items = [(); 3].map(|_| replay.draw().unwrap().unwrap().item);
            assert_eq!(items, [0, 1, 2]);
        }
    }
}

#[test]
fn a_rule_does_not_approve_a_changed_branch_or_decision() {
    let mut plan = Plan::new(
        &[pool(&[1]), pool(&[2])],
        vec![1, 1],
        Permutation::Sequential,
    );
    plan.branch(vec![1, 1], 10, [8, 8]);
    plan.edit(1, |s| s.predecessor_cut = Some(id(5)));
    let approved = plan.chain.pop().unwrap();
    plan.cursor().chain.pop();
    let order = plan.checked();
    let after = order.activate(&approved, id(5), LIMIT).unwrap();
    let OrderRecord::Curriculum(c) = &plan.curriculum else {
        panic!()
    };
    let links = OrderLinks {
        order: c.order,
        initial: &c.segments,
        alternatives: &c.rules,
        approvals: &plan.approvals,
        seed: 11,
        step_order: c.order,
        predecessor: Boundary::CommittedCut(id(5)),
        current_cut: id(7),
    };
    let reopen = |entry: &OrderRecord| {
        let OrderRecord::Cursor(mut cursor) = after.clone() else {
            panic!()
        };
        cursor.chain[1] = entry.id(LIMIT).unwrap();
        links.check(
            &plan.program,
            &plan.curriculum,
            &[plan.chain[0].clone(), entry.clone()],
            &OrderRecord::Cursor(cursor),
            LIMIT,
        )
    };
    reopen(&approved).unwrap();
    for change_branch in [true, false] {
        let mut changed = approved.clone();
        let OrderRecord::Segment(s) = &mut changed else {
            panic!()
        };
        if change_branch {
            s.branch += 1;
        } else {
            s.decision = Some(id(11));
        }
        assert!(order.activate(&changed, id(5), LIMIT).is_err());
        assert!(reopen(&changed).is_err());
    }
}
