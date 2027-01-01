use mf_reference::{Element, Error, Node, Program, Region, Type, reference};

fn check_both_arms(bad: Node, error: Error) {
    for selector in [0, 1] {
        let scalar = Type::Array(Element::F32, vec![]);
        let mut main = Region::default();
        main.nodes.push(Node {
            op: "const".into(),
            word: selector,
            types: vec![Type::Array(Element::Bool, vec![])],
            results: vec!["choose".into()],
            ..Node::default()
        });
        // If a value is evaluated before validation completes, this negation
        // reports IntegerOverflow instead of the fault in the selected program.
        let byte = Type::Array(Element::I8, vec![]);
        main.nodes.push(Node {
            op: "const".into(),
            word: 128,
            types: vec![byte.clone()],
            results: vec!["min".into()],
            ..Node::default()
        });
        main.nodes.push(Node {
            op: "neg".into(),
            args: vec!["min".into()],
            types: vec![byte],
            results: vec!["overflow".into()],
            ..Node::default()
        });
        main.nodes.push(Node {
            op: "const".into(),
            types: vec![scalar.clone()],
            results: vec!["x".into()],
            ..Node::default()
        });
        main.nodes.push(Node {
            op: "cond".into(),
            args: vec!["choose".into(), "x".into()],
            regions: vec!["bad".into(), "ok".into()],
            types: vec![scalar.clone()],
            results: vec!["out".into()],
            ..Node::default()
        });
        main.returns = vec!["out".into(), "overflow".into()];
        let ok = Region {
            nodes: vec![Node {
                op: "param".into(),
                results: vec!["p".into()],
                types: vec![scalar],
                ..Node::default()
            }],
            returns: vec!["p".into()],
        };
        let mut broken = ok.clone();
        broken.nodes.push(bad.clone());
        let program = Program {
            regions: [
                ("main".into(), main),
                ("bad".into(), broken),
                ("ok".into(), ok),
            ]
            .into(),
        };
        assert_eq!(reference(&program, &[]).unwrap_err(), error);
    }
}

#[test]
fn float_cond_is_invalid_before_evaluation() {
    check_both_arms(
        Node {
            op: "cond".into(),
            args: vec!["p".into(), "p".into()],
            regions: vec!["ok".into(), "ok".into()],
            types: vec![Type::Array(Element::F32, vec![])],
            results: vec!["inner".into()],
            ..Node::default()
        },
        Error::ShapeMismatch,
    );
}

#[test]
fn zero_child_split_is_invalid_before_evaluation() {
    check_both_arms(
        Node {
            op: "rng_split".into(),
            args: vec!["p".into()],
            ..Node::default()
        },
        Error::SettingInvalid,
    );
}
