use super::{Block, Family, Gate, Limits, Pathway, Space, Variant};
use Family::{Adapted, Composed, Stock};
use Pathway::{Primary, Reserve};

fn variant(path: Pathway, family: Family, key: &'static [u8]) -> Variant<'static> {
    Variant {
        path,
        family,
        key,
        preference: 0,
    }
}
fn stock() -> Variant<'static> {
    variant(Primary(0), Stock, b"s")
}
fn adapted() -> Variant<'static> {
    variant(Primary(1), Adapted, b"a")
}
fn space(domains: Vec<Vec<Variant<'static>>>) -> Space<'static> {
    Space {
        domains,
        edges: vec![],
        fork: false,
        reset: false,
    }
}
fn limits() -> Limits {
    Limits {
        steps: 10000,
        kernels: 100,
        record_slots: 1000,
    }
}
fn reject(why: &'static str) -> Result<(), Block> {
    Err(Block::Excluded(why))
}

#[test]
fn prefer_whole_pathways_before_crossings_and_reserves() {
    let fallback = variant(Reserve(0), Stock, b"fallback");
    let compiled = variant(Primary(2), Composed, b"c");
    let mut s = space(vec![
        vec![fallback, adapted(), stock()],
        vec![fallback, stock(), adapted(), compiled],
    ]);
    s.edges.push((0, 1));
    let r = s.search(limits(), |_, _| Ok(()));
    assert_eq!(r.chosen, Some(vec![2, 1]));
    assert!(!r.unfinished);
    let r = s.search(limits(), |gate, choices| {
        if gate == Gate::Whole && choices[0] == Some(2) {
            return reject("joint capacity");
        }
        Ok(())
    });
    assert_eq!(r.chosen, Some(vec![1, 2]));
    assert!(
        r.refused
            .iter()
            .any(|e| e.gate == Gate::Whole && e.cause == Block::Excluded("joint capacity"))
    );
    let r = s.search(limits(), |gate, choices| {
        if gate == Gate::Whole && choices[1] != Some(3) {
            return reject("guard conflict");
        }
        Ok(())
    });
    assert_eq!(r.chosen, Some(vec![1, 3]));
    let r = s.search(limits(), |gate, choices| {
        if gate == Gate::Whole && choices != [Some(0), Some(0)] {
            return reject("unavailable");
        }
        Ok(())
    });
    assert_eq!(r.chosen, Some(vec![0, 0]));
}

#[test]
fn joint_constraints_rule_out_a_pairwise_feasible_odd_cycle() {
    let mut s = space(vec![vec![stock(), adapted()]; 3]);
    s.edges = vec![(0, 1), (1, 2), (2, 0)];
    let mut assembled = false;
    let r = s.search(limits(), |gate, p| {
        if let Gate::Edge(i) = gate {
            let (a, b) = s.edges[i];
            assert!(p[a].is_some() && p[b].is_some());
            if p[a] == p[b] {
                return reject("different placements required");
            }
        }
        if gate == Gate::Whole {
            assembled = true;
        }
        Ok(())
    });
    assert!(!assembled);
    assert!(r.chosen.is_none() && !r.unfinished);
    assert!(!r.refused.is_empty());
}

#[test]
fn fork_reset_and_every_fallback_are_checked_on_a_complete_assignment() {
    let mut s = space(vec![vec![stock(), adapted()]]);
    s.fork = true;
    s.reset = true;
    for required in [
        Gate::Node(0),
        Gate::Region(0),
        Gate::Fork,
        Gate::Reset,
        Gate::Whole,
        Gate::Program,
        Gate::Fallbacks,
    ] {
        let r = s.search(limits(), |gate, p| {
            if gate == required {
                assert!(p[0].is_some());
                return reject("no matching evidence");
            }
            Ok(())
        });
        assert_eq!(r.chosen, None);
        assert!(!r.unfinished);
        for i in 0..2 {
            assert!(
                r.refused
                    .iter()
                    .any(|e| e.gate == required && e.choices == [Some(i)])
            );
        }
    }
}

#[test]
fn kernel_limit_and_program_budget_never_prove_exclusion() {
    let s = space(vec![vec![stock(), adapted()]]);
    let mut visited = 0;
    let r = s.search(
        Limits {
            kernels: 1,
            ..limits()
        },
        |gate, _| {
            if gate == Gate::Node(0) {
                visited += 1;
            }
            reject("unsupported")
        },
    );
    assert_eq!(visited, 1);
    assert!(r.chosen.is_none() && r.unfinished);
    for cap in [
        Limits {
            steps: 0,
            ..limits()
        },
        Limits {
            kernels: 0,
            ..limits()
        },
        Limits {
            record_slots: 0,
            ..limits()
        },
    ] {
        let r = s.search(cap, |_, _| reject("unsupported"));
        assert!(r.chosen.is_none() && r.unfinished);
    }
    let r = s.search(limits(), |gate, _| {
        if gate == Gate::Program {
            Err(Block::Budget)
        } else {
            Ok(())
        }
    });
    assert!(r.chosen.is_none() && r.unfinished);
    assert!(r.refused.iter().any(|e| e.cause == Block::Budget));
    let r = s.search(limits(), |gate, p| {
        if gate == Gate::Program && p[0] == Some(0) {
            Err(Block::Budget)
        } else {
            Ok(())
        }
    });
    assert_eq!(r.chosen, Some(vec![1]));
    assert!(r.unfinished);
}

#[test]
fn minimize_boundaries_then_preference_and_canonical_bytes() {
    let mut s = space(vec![
        vec![stock()],
        vec![adapted(), stock()],
        vec![adapted()],
        vec![stock()],
    ]);
    s.edges = vec![(0, 1), (1, 2), (1, 3)];
    let r = s.search(limits(), |_, _| Ok(()));
    assert_eq!(r.chosen, Some(vec![0, 1, 0, 0]));
    let mut first = variant(Primary(0), Composed, b"z");
    let second = variant(Primary(0), Composed, b"a");
    let mut s = space(vec![vec![first, second]]);
    assert_eq!(s.search(limits(), |_, _| Ok(())).chosen, Some(vec![1]));
    first.preference = 1;
    s.domains[0] = vec![
        Variant {
            preference: 2,
            ..second
        },
        first,
    ];
    assert_eq!(s.search(limits(), |_, _| Ok(())).chosen, Some(vec![1]));
}

#[test]
fn invalid_edge_or_empty_domain_never_returns_a_plan() {
    let mut bad = space(vec![vec![stock()]]);
    bad.edges.push((0, 1));
    for s in [bad, space(vec![]), space(vec![vec![]])] {
        let r = s.search(limits(), |_, _| Ok(()));
        assert!(r.chosen.is_none() && !r.unfinished);
        assert!(!r.refused.is_empty());
    }
}

#[test]
fn incompatible_route_sets_leave_a_reason() {
    let s = space(vec![vec![stock()], vec![variant(Reserve(0), Stock, b"r")]]);
    let r = s.search(limits(), |_, _| Ok(()));
    assert_eq!(r.chosen, None);
    assert!(!r.unfinished);
    assert!(r.refused.iter().any(|e| e.gate == Gate::Domain));
}

#[test]
fn a_checked_mixed_incumbent_survives_a_later_capped_check() {
    let mut s = space(vec![
        vec![stock()],
        vec![adapted(), stock()],
        vec![adapted()],
    ]);
    s.edges = vec![(0, 1), (1, 2)];
    let mut attempts = 0;
    let r = s.search(limits(), |gate, _| {
        if gate == Gate::Fallbacks {
            attempts += 1;
            if attempts > 1 {
                return Err(Block::Budget);
            }
        }
        Ok(())
    });
    assert_eq!(attempts, 2);
    assert_eq!(r.chosen, Some(vec![0, 0, 0]));
    assert!(r.unfinished);
}

#[test]
fn mixed_search_minimizes_crossings_before_canonical_order() {
    let mut s = space(vec![
        vec![stock()],
        vec![adapted(), stock()],
        vec![adapted()],
        vec![stock()],
    ]);
    s.edges = vec![(0, 1), (1, 2), (1, 3)];
    // The first complete assignment has two crossings. At every step
    // limit, return only an assignment which passed its final gate.
    let mut partial = false;
    let mut finished = false;
    for steps in 0..limits().steps {
        let mut checked = Vec::new();
        let report = s.search(Limits { steps, ..limits() }, |gate, p| {
            if gate == Gate::Fallbacks {
                checked.push(p.iter().copied().flatten().collect::<Vec<_>>());
            }
            Ok(())
        });
        if let Some(plan) = report.chosen {
            assert!(checked.contains(&plan));
            if report.unfinished {
                partial = true;
            } else {
                assert_eq!(plan, [0, 1, 0, 0]);
                finished = true;
                break;
            }
        } else {
            assert!(report.unfinished);
        }
    }
    assert!(partial && finished);
}
