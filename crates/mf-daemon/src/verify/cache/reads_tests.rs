use super::*;
use mf_types::records::{
    Lookup, LookupRead, LookupResult, ObservedRead, Producer, Query, QueryRead, ReadCoverage,
    ReadDeclaration, ReadHandle, ReadSelector, Set,
};

pub(super) fn observations() -> (ReadDeclaration, ReadHandle) {
    let lookup = Lookup {
        kind: "definition".into(),
        key: Box::from(&b"width"[..]),
    };
    let query = Query {
        kind: "bound".into(),
        predicate: [3; 32],
        exclusions: [4; 32],
        ordering: [5; 32],
        ties: [6; 32],
    };
    let declaration = ReadDeclaration {
        producer: Producer::Solver,
        executable_closure: [1; 32],
        configuration: [2; 32],
        visibility: [7; 32],
        allowed: Set(vec![
            ReadSelector::Lookup(Box::new(lookup.clone())),
            ReadSelector::Query(Box::new(query.clone())),
        ]),
        coverage: ReadCoverage::Reviewed([8; 32]),
    };
    let handle = ReadHandle {
        declaration: *ObjectType::BLOB
            .id_of(&declaration.encode(4096, 16).unwrap())
            .as_bytes(),
        authorized_view: [9; 32],
        catalog_generation: 1,
        actual: vec![
            ObservedRead::Lookup(Box::new(LookupRead {
                selector: lookup,
                result: LookupResult::Absent,
                default: Some([10; 32]),
                visibility: declaration.visibility,
            })),
            ObservedRead::Query(Box::new(QueryRead {
                selector: query,
                ordered_results: vec![],
                default: None,
                visibility: declaration.visibility,
            })),
        ],
    };
    (declaration, handle)
}

#[test]
fn absent_empty_repeated_and_reordered_reads_all_have_distinct_bindings() {
    let (declaration, handle) = observations();
    let bind = |h: &ReadHandle| read_binding(&declaration, h, 4096, 16).unwrap();
    let mut seen = std::collections::BTreeSet::from([bind(&handle)]);
    for i in 0..9 {
        let mut h = handle.clone();
        let [ObservedRead::Lookup(lookup), ObservedRead::Query(query)] = &mut h.actual[..] else {
            unreachable!()
        };
        match i {
            0 => lookup.result = LookupResult::Found([10; 32]),
            1 => lookup.default = None,
            2 => query.ordered_results = vec![[1; 32], [2; 32]],
            3 => query.ordered_results = vec![[2; 32], [1; 32]],
            4 => h.actual.swap(0, 1),
            5 => h.actual.truncate(1),
            6 => h.actual.push(h.actual[0].clone()),
            7 => h.catalog_generation += 1,
            _ => h.authorized_view = [11; 32],
        }
        assert!(seen.insert(bind(&h)), "read change {i} was lost");
    }
}

#[test]
fn an_unknown_read_closure_or_an_undeclared_read_cannot_support_reuse() {
    let (decl, handle) = observations();
    for i in 0..6 {
        let (mut d, mut h) = (decl.clone(), handle.clone());
        let [ObservedRead::Lookup(lookup), ObservedRead::Query(query)] = &mut h.actual[..] else {
            unreachable!()
        };
        match i {
            0 => lookup.selector.kind.push('x'),
            1 => query.selector.ties = [11; 32],
            2 => lookup.visibility = [11; 32],
            3 => query.visibility = [11; 32],
            4 => d.configuration = [12; 32],
            _ => {
                d.coverage = ReadCoverage::Unknown;
                h.declaration = *ObjectType::BLOB
                    .id_of(&d.encode(4096, 16).unwrap())
                    .as_bytes();
            }
        }
        assert!(
            read_binding(&d, &h, 4096, 16).is_err(),
            "read change {i} was accepted"
        );
    }
    assert!(read_binding(&decl, &handle, 1, 16).is_err());
    assert!(read_binding(&decl, &handle, 4096, 1).is_err());
}
