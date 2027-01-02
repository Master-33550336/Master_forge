use std::process::Command;

fn tree(args: &[&str]) -> String {
    let output = Command::new(env!("CARGO"))
        .args([
            "tree",
            "--offline",
            "--locked",
            "--prefix",
            "none",
            "--format",
            "{p}|{f}|",
        ])
        .args(args)
        .output()
        .expect("run cargo tree");
    assert!(
        output.status.success(),
        "cargo tree failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

fn num_traits(tree: &str) -> Vec<Vec<&str>> {
    let mut rows = Vec::new();
    for line in tree.lines().filter(|s| s.starts_with("num-traits v")) {
        let features = line.split('|').nth(1).expect("expected feature list");
        rows.push(features.split(',').collect());
    }
    assert!(!rows.is_empty(), "cargo tree did not list num-traits");
    rows
}

#[test]
fn evaluator_alone_has_no_libm() {
    let graph = tree(&["-p", "forge-decision", "-e", "features"]);
    assert!(!graph.lines().any(|line| line.starts_with("libm v")));
    for features in num_traits(&graph) {
        assert!(!features.contains(&"libm"), "num-traits: {features:?}");
    }
}

// In num-traits 0.2.19 every libm path is compiled only without std.
fn workspace_features_ok(graph: &str) -> bool {
    num_traits(graph)
        .iter()
        .all(|features| !features.contains(&"libm") || features.contains(&"std"))
}

#[test]
fn workspace_keeps_libm_paths_off() {
    let graph = tree(&["--workspace"]);
    assert!(
        workspace_features_ok(&graph),
        "num-traits has libm without std"
    );
}

#[test]
fn check_each_num_traits_build() {
    let both = "num-traits v0.2.19|default,libm,std|";
    assert!(workspace_features_ok(both));
    assert!(!workspace_features_ok(&format!(
        "{both}\nnum-traits v0.2.19|libm|"
    )));
}
