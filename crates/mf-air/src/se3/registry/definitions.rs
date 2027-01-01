//! Compile just the embedded, versioned definitions. The notation is never
//! accepted on an untrusted input path.
use super::*;
mod body;
pub(super) const SOURCE: &str = include_str!("../../../../../schemas/air-se3/definitions-v1.txt");
pub(super) struct Registry {
    pub(super) meanings: BTreeMap<Text, Record>,
    pub(super) records: BTreeMap<exchange::Key, Record>,
}
pub(super) static REGISTERED: LazyLock<Registry> = LazyLock::new(|| {
    let mut registry = BTreeMap::new();
    let mut bodies = body::Bodies::new();
    for definition in SOURCE.split("\ndefinition ").skip(1) {
        let lines = definition
            .lines()
            .take_while(|s| !s.is_empty())
            .collect::<Vec<_>>();
        let name = lines[0];
        let mut f = Block::from([
            ("elements", vec![]),
            ("operands", vec![]),
            ("results", vec![]),
            ("settings", vec![]),
            ("commutes", vec![]),
            ("children", vec!["exactly 0"]),
        ]);
        let mut instructions = vec![];
        for line in &lines[1..] {
            let (key, value) = line.split_once(' ').unwrap();
            let field = match key {
                "operand" => "operands",
                "result" => "results",
                "element" => "elements",
                "setting" => "settings",
                "let" | "need" | "gives" | "open" | "emit" => {
                    instructions.push(instruction(key, value));
                    continue;
                }
                other => other,
            };
            f.entry(field).or_default().push(value);
        }
        let (dialect, local) = name.split_once('/').unwrap();
        let (op, version) = local.split_once('@').unwrap();
        let (sig, defaults) = Binders::default().signature(&f);
        let rule = match f["rule"][0] {
            "match" => unit(1),
            "elementwise" => unit(2),
            "table" => sum(
                3,
                &[&tuple(&[
                    &(f["operands"].len() as u64).to_le_bytes(),
                    &list(&instructions),
                ])],
            ),
            _ => unreachable!("registered rule"),
        };
        let numerics = if f["numerics"][0].starts_with("reduction(") {
            sum(1, &[&expr(arguments(f["numerics"][0]))])
        } else {
            enumeration("numerics", f["numerics"][0])
        };
        let promise = promise(&f);
        let total = wire::tag(&rule) == 1
            && admission::claims::total(
                &decode::signature(&sig),
                true,
                f.get("promise").is_some_and(|p| p[0] == "all"),
            );
        let effects = tuple(&[&tuple(&[]), &[total.into()], &[1], &unit(0), &unit(0)]);
        let region = bodies.root(f["body"][0], false);
        let m = Record::encode(
            Tag::Meaning,
            &[
                dialect.as_bytes(),
                op.as_bytes(),
                &version.parse::<u32>().unwrap().to_le_bytes(),
                &sig,
                &defaults,
                &rule,
                &enumeration("flow", f["flow"][0]),
                &effects,
                &unit(0),
                &numerics,
                &pairs(&f),
                &tuple(&[&[], &tuple(&[])]),
                &sum(2, &[&region]),
                &promise,
                &unit(0),
                &tuple(&[&tuple(&[&unit(1), &region])]),
            ],
        )
        .expect("registered definition");
        registry.insert(name, m);
    }
    Registry {
        meanings: registry,
        records: bodies.records,
    }
});
fn promise(f: &Block) -> Vec<u8> {
    let Some(kind) = f.get("promise") else {
        return unit(0);
    };
    let mut values = vec![true];
    for variable in &f["elements"] {
        let domain = variable.split(": ").nth(1).unwrap();
        values = values
            .into_iter()
            .flat_map(|ok| {
                domain
                    .split_whitespace()
                    .map(move |d| ok && (kind[0] == "all" || element_type(d).floating()))
            })
            .collect();
    }
    let bits = values
        .into_iter()
        .map(|v| vec![u8::from(v)])
        .collect::<Vec<_>>();
    sum(1, &[&list(&bits)])
}
fn args(s: &str) -> Vec<&str> {
    let mut nested = 0;
    s.split(|c| match c {
        '[' | '(' => {
            nested += 1;
            false
        }
        ']' | ')' => {
            nested -= 1;
            false
        }
        ',' => nested == 0,
        _ => false,
    })
    .map(str::trim)
    .filter(|x| !x.is_empty())
    .collect()
}
fn arguments(s: &str) -> &str {
    s.split_once('(').unwrap().1.strip_suffix(')').unwrap()
}
fn entries(s: &str) -> Vec<&str> {
    args(s.strip_prefix('[').unwrap().strip_suffix(']').unwrap())
}
fn expr_type(s: &str) -> Vec<u8> {
    if s.starts_with("list(") {
        sum(3, &[&expr_type(arguments(s))])
    } else {
        enumeration("expr_type", s)
    }
}
pub(in crate::se3) fn expr(s: &str) -> Vec<u8> {
    if s == "declared" {
        return unit(3);
    }
    let name = s.split_once('(').unwrap().0;
    let tag = wire::tag(&enumeration("expr", name));
    let a = args(arguments(s));
    match name {
        "int" => sum(tag, &[&a[0].parse::<i64>().unwrap().to_le_bytes()]),
        "setting" | "local" | "shape" => sum(tag, &[&word(a[0])]),
        "list" => sum(
            tag,
            &[
                &expr_type(a[0]),
                &list(&entries(a[1]).into_iter().map(expr).collect::<Vec<_>>()),
            ],
        ),
        _ => {
            let children = a.into_iter().map(expr).collect::<Vec<_>>();
            sum(tag, &children.iter().map(Vec::as_slice).collect::<Vec<_>>())
        }
    }
}
fn argument(s: &str) -> Vec<u8> {
    let a = args(arguments(s));
    if s.starts_with("view(") {
        sum(0, &[&word(a[0]), &expr(a[1])])
    } else {
        sum(1, &[&boundary::dtype(element_type(a[0])), &expr(a[1])])
    }
}
pub(in crate::se3) fn instruction(name: &str, s: &str) -> Vec<u8> {
    match name {
        "let" => sum(0, &[&expr(s)]),
        "need" => {
            let (e, f) = s.split_once(" else ").unwrap();
            sum(1, &[&expr(e), &enumeration("fault", f)])
        }
        "gives" => sum(2, &[&expr(s)]),
        "open" => sum(3, &[&word(s)]),
        "emit" => {
            let (count, s) = s.split_once(' ').unwrap();
            let count = if count == "none" {
                unit(0)
            } else {
                sum(1, &[&expr(arguments(count))])
            };
            sum(
                4,
                &[
                    &count,
                    &list(&entries(s).into_iter().map(argument).collect::<Vec<_>>()),
                ],
            )
        }
        _ => unreachable!("registered instruction"),
    }
}
