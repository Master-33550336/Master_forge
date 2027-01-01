use mf_air::{AirBuilder, Arena, Op, Role, Type, inspection};

#[test]
fn site_numbers_survive_a_skipped_sibling_and_its_users() {
    let mut b = AirBuilder::new();
    let mut w = Op::builtin("weight", Type::f32([]), 7);
    w.role = Role::Parameter {
        slot: 7,
        instance: 2,
    };
    let x = b.op(w, &[]);
    let a = b.op(Op::builtin("square", Type::f32([]), 0), &[x]);
    let y = b.op(Op::builtin("const", Type::f32([]), 0), &[]);
    let root = b.region(&[], &[a, y]);
    let mut store = Arena::default();
    let id = store.intern(&b, root).unwrap();
    let reader = store.read(id).unwrap();
    let sites = inspection::ordered_sites(&reader).unwrap();
    assert_eq!(reader.views().len(), 4);
    assert_eq!(sites.len(), 1);
    assert_eq!(sites[&2], b.ordered(y).unwrap());
}
