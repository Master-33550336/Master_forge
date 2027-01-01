//! Interpret the small, fixed vocabulary of the embedded grammar once.
//! Record input never supplies a type expression or a limit to this parser.
use super::*;
use std::collections::{BTreeMap, BTreeSet};
type Name = &'static str;
type Fields = Vec<Name>;
enum Kind {
    Tuple(Fields),
    Sum(BTreeMap<u32, Fields>),
    List(Name, u64, bool),
    Fixed(usize),
    Bytes(u64),
}
struct Grammar {
    limits: BTreeMap<Name, u64>,
    kinds: BTreeMap<Name, Kind>,
}
static TYPES: LazyLock<Grammar> = LazyLock::new(Grammar::load);
pub(super) fn limit_named(name: &str) -> u64 {
    TYPES.limits[name]
}

fn fields(mut spec: Name) -> Fields {
    let mut names = vec![];
    while let Some((_, rest)) = spec.split_once(": ") {
        let mut level = 0;
        let end = rest
            .find(|c| match c {
                '(' => {
                    level += 1;
                    false
                }
                ')' => {
                    level -= 1;
                    false
                }
                ',' => level == 0,
                _ => false,
            })
            .unwrap_or(rest.len());
        names.push(&rest[..end]);
        spec = &rest[end..];
    }
    names
}
impl Grammar {
    fn load() -> Self {
        let mut limits = BTreeMap::new();
        for line in GRAMMAR
            .split_once("[limit]\n")
            .unwrap()
            .1
            .lines()
            .take_while(|l| !l.is_empty())
        {
            let (key, value) = line.split_once(" = ").unwrap();
            limits.insert(key, value.parse().unwrap());
        }
        let mut kinds = BTreeMap::new();
        for (name, size) in [
            ("u8", 1),
            ("bool", 1),
            ("u32", 4),
            ("u64", 8),
            ("i64", 8),
            ("digest", 32),
        ] {
            kinds.insert(name, Kind::Fixed(size));
        }
        let mut pending = vec!["list(u64, axes)", "set(u64, axes)"];
        for block in GRAMMAR.split("\n[type.").skip(1) {
            let (name, body) = block.split_once("]\n").unwrap();
            let mut lines = body.lines();
            let kind = lines.next().unwrap();
            let entries = lines
                .skip(1)
                .take_while(|l| *l != "]")
                .map(|l| l.trim().trim_end_matches(',').trim_matches('"'));
            let rule = if kind == "kind = \"tuple\"" {
                let parts: Vec<_> = entries.map(|l| l.split_once(": ").unwrap().1).collect();
                pending.extend(parts.iter().copied());
                Kind::Tuple(parts)
            } else {
                let mut cases = BTreeMap::new();
                for entry in entries {
                    let (tag, case) = entry.split_once(' ').unwrap();
                    let parts = case
                        .split_once(": ")
                        .map_or_else(Vec::new, |(_, spec)| fields(spec));
                    pending.extend(parts.iter().copied());
                    cases.insert(tag.parse().unwrap(), parts);
                }
                Kind::Sum(cases)
            };
            kinds.insert(name, rule);
        }
        while let Some(name) = pending.pop() {
            if kinds.contains_key(name) {
                continue;
            }
            let (form, arg) = name.strip_suffix(')').unwrap().split_once('(').unwrap();
            let kind = match form {
                "list" | "set" => {
                    let (item, cap) = arg.rsplit_once(", ").unwrap();
                    pending.push(item);
                    Kind::List(item, limits[cap], form == "set")
                }
                "option" => {
                    pending.push(arg);
                    Kind::Sum(BTreeMap::from([(0, vec![]), (1, vec![arg])]))
                }
                "text" | "bytes" => Kind::Bytes(limits[arg]),
                _ => unreachable!("unknown type in the embedded schema"),
            };
            kinds.insert(name, kind);
        }
        Self { limits, kinds }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Value<'a> {
    name: Name,
    bytes: &'a [u8],
}
impl<'a> Value<'a> {
    /// Checks structure and local spelling only, including the spelling
    /// of fields present in values that no usable program can contain.
    pub fn read(name: &str, bytes: &'a [u8]) -> Result<Self> {
        let (&name, _) = TYPES
            .kinds
            .get_key_value(name)
            .ok_or_else(|| error("Unsupported", "operation"))?;
        let value = Self { name, bytes };
        walk(value, None)?;
        Ok(value)
    }
    pub fn encode(self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.bytes.len());
        walk(self, Some(&mut out)).expect("immutable checked bytes");
        out
    }
    pub fn bytes(self) -> &'a [u8] {
        self.bytes
    }
}

// All widths and child slices are checked before a field enters the stack.
fn take<'a>(data: &mut &'a [u8], len: u64) -> Result<&'a [u8]> {
    let n = usize::try_from(len).map_err(|_| malformed("short"))?;
    let (first, rest) = data.split_at_checked(n).ok_or_else(|| malformed("short"))?;
    *data = rest;
    Ok(first)
}
pub(super) fn count(data: &mut &[u8]) -> Result<u64> {
    Ok(u64::from_le_bytes(take(data, 8)?.try_into().unwrap()))
}
pub(super) fn next<'a>(data: &mut &'a [u8]) -> Result<&'a [u8]> {
    let n = count(data)?;
    take(data, n)
}
#[derive(Clone, Copy, Default)]
struct Depth {
    ty: u64,
    length: u64,
    expr: u64,
}
impl Depth {
    fn enter(&mut self, name: Name) -> Result<()> {
        let (depth, cap) = match name {
            "type" => (&mut self.ty, "type_depth"),
            "constraint" | "dim" => (&mut self.length, "length_depth"),
            "expr" | "expr_type" => (&mut self.expr, "expression_depth"),
            _ => return Ok(()),
        };
        *depth += 1;
        if *depth > limit_named(cap) {
            return Err(limit());
        }
        Ok(())
    }
}

enum Children {
    Fields(&'static [Name]),
    Repeated(Name, bool),
}
struct Frame<'a> {
    value: Value<'a>,
    rest: &'a [u8],
    children: Children,
    total: usize,
    index: usize,
    depth: Depth,
}
fn enter<'a>(
    v: Value<'a>,
    mut depth: Depth,
    output: &mut Option<&mut Vec<u8>>,
) -> Result<Option<Frame<'a>>> {
    depth.enter(v.name)?;
    let mut rest = v.bytes;
    let children = match &TYPES.kinds[v.name] {
        Kind::Fixed(size) => {
            if rest.len() != *size {
                return Err(malformed("field length"));
            }
            if v.name == "bool" && rest[0] > 1 {
                return Err(malformed("boolean"));
            }
            if let Some(out) = output {
                out.extend_from_slice(rest)
            }
            return Ok(None);
        }
        Kind::Bytes(max) => {
            if rest.len() as u64 > *max {
                return Err(limit());
            }
            if v.name.starts_with("text(")
                && (std::str::from_utf8(rest).is_err()
                    || (rest.is_empty() && v.name != "text(rule_text)"))
            {
                return Err(malformed("text"));
            }
            if let Some(out) = output {
                out.extend_from_slice(rest)
            }
            return Ok(None);
        }
        Kind::Tuple(fields) => Children::Fields(fields),
        Kind::Sum(cases) => {
            let k = u32::from_le_bytes(take(&mut rest, 4)?.try_into().unwrap());
            let fields = cases.get(&k).ok_or_else(|| malformed("tag"))?;
            if let Some(out) = output {
                out.extend(k.to_le_bytes())
            }
            Children::Fields(fields)
        }
        Kind::List(item, _, set) => Children::Repeated(item, *set),
    };
    let n = count(&mut rest)?;
    if let Kind::List(_, cap, _) = TYPES.kinds[v.name]
        && n > cap
    {
        return Err(limit());
    }
    if n > (rest.len() / 8) as u64 {
        return Err(malformed("short"));
    }
    if let Children::Fields(f) = children
        && n != f.len() as u64
    {
        return Err(malformed("field count"));
    }
    if let Some(out) = output {
        out.extend(n.to_le_bytes())
    }
    Ok(Some(Frame {
        value: v,
        rest,
        children,
        total: n as usize,
        index: 0,
        depth,
    }))
}
fn walk(v: Value<'_>, mut output: Option<&mut Vec<u8>>) -> Result<()> {
    let mut stack = Vec::new();
    let mut at = 0;
    let mut run = || -> Result<()> {
        if let Some(root) = enter(v, Depth::default(), &mut output)? {
            stack.push(root)
        }
        while let Some(frame) = stack.last_mut() {
            at = frame.rest.as_ptr() as usize - v.bytes.as_ptr() as usize;
            if frame.index == frame.total {
                if !frame.rest.is_empty() {
                    return Err(malformed("field length"));
                }
                at = frame.value.bytes.as_ptr() as usize - v.bytes.as_ptr() as usize;
                if let Children::Repeated(_, true) = frame.children {
                    order(items(frame.value.bytes))?;
                }
                spelling(frame.value)?;
                stack.pop();
                continue;
            }
            let name = match frame.children {
                Children::Fields(f) => f[frame.index],
                Children::Repeated(item, _) => item,
            };
            frame.index += 1;
            let bytes = next(&mut frame.rest)?;
            at += 8;
            if let Some(out) = &mut output {
                out.extend((bytes.len() as u64).to_le_bytes())
            }
            if let Some(child) = enter(Value { name, bytes }, frame.depth, &mut output)? {
                stack.push(child)
            }
        }
        Ok(())
    };
    run().map_err(|mut e| {
        e.offset = at;
        e
    })
}
pub(super) fn order<T: Ord + Copy>(values: impl Iterator<Item = T>) -> Result<()> {
    let mut seen = BTreeSet::new();
    let mut previous = None;
    let mut sorted = true;
    for x in values {
        if !seen.insert(x) {
            return Err(error("Duplicate", "entry"));
        }
        sorted &= previous.is_none_or(|p| p < x);
        previous = Some(x);
    }
    if !sorted {
        return Err(error("NotCanonical", "order"));
    }
    Ok(())
}

// Only used after the nested fields have passed the framing checks.
pub(super) fn items(mut bytes: &[u8]) -> impl Iterator<Item = &[u8]> {
    let n = count(&mut bytes).unwrap();
    (0..n).map(move |_| next(&mut bytes).unwrap())
}
pub(super) fn field(b: &[u8], i: usize) -> &[u8] {
    items(b).nth(i).unwrap()
}
pub(super) fn tag(b: &[u8]) -> u32 {
    u32::from_le_bytes(b[..4].try_into().unwrap())
}
pub(super) fn arg(b: &[u8], i: usize) -> &[u8] {
    field(&b[4..], i)
}
pub(super) fn some(b: &[u8]) -> Option<&[u8]> {
    (tag(b) == 1).then(|| arg(b, 0))
}
fn num(b: &[u8]) -> i64 {
    i64::from_le_bytes(b.try_into().unwrap())
}
fn literal(b: &[u8]) -> Option<i64> {
    (tag(b) == 1).then(|| num(arg(b, 0)))
}
// Local spelling is checked on exit, after every child and the final byte.
// A closed subexpression must itself already be a literal.
fn spelling(v: Value<'_>) -> Result<()> {
    let b = v.bytes;
    let bad = match v.name {
        "dim" => match tag(b) {
            2 | 6 => tag(arg(b, 0)) == 1 && tag(arg(b, 1)) == 1,
            3 => tag(arg(b, 1)) == 1,
            4 | 5 => tag(arg(b, 0)) == 1,
            _ => false,
        },
        "constraint" => constraint(b),
        "length" if tag(b) == 0 => some(arg(b, 0)).is_some_and(|range| {
            let low = field(range, 0);
            tag(low) != 1 && some(field(range, 1)) == Some(low)
        }),
        "setting_type" if tag(b) == 0 => number_limit(b),
        "start" | "reset" => tag(b) == 2 && arg(b, 0).iter().all(|x| *x == 0),
        "interface" => items(field(b, 1)).any(entry_spelling),
        "region" | "region_boundary" => {
            let first = if v.name == "region" { 4 } else { 2 };
            items(field(b, first))
                .zip(items(field(b, first + 1)))
                .any(|(a, z)| matches!(tag(z), 1 | 2) && a == z)
        }
        _ => false,
    };
    if bad {
        Err(error("NotCanonical", "spelling"))
    } else {
        Ok(())
    }
}
pub(super) fn entry_spelling(c: &[u8]) -> bool {
    match tag(c) {
        0 => tag(arg(c, 0)) == 0 && tag(arg(c, 1)) == 1,
        2 => tag(arg(c, 0)) == 0,
        _ => false,
    }
}
fn constraint(b: &[u8]) -> bool {
    let left = arg(b, 0);
    let right = arg(b, 1);
    match tag(b) {
        0 => left > right || (left == right && tag(left) == 1),
        1 => {
            let n = num(right);
            n > 0 && literal(left).is_some_and(|x| x % n == 0)
        }
        2 => {
            let low = field(right, 0);
            let high = some(field(right, 1));
            high == Some(low)
                || literal(left).is_some_and(|x| {
                    literal(low).is_some_and(|l| l <= x)
                        && high.is_none_or(|h| literal(h).is_some_and(|k| x <= k))
                })
        }
        3 => left > right,
        _ => unreachable!(),
    }
}
fn number_limit(b: &[u8]) -> bool {
    let (low, high) = match tag(arg(b, 0)) {
        4..=7 => {
            let bits = 64 >> (tag(arg(b, 0)) - 4);
            (-(1i128 << (bits - 1)), (1i128 << (bits - 1)) - 1)
        }
        8..=11 => {
            let bits = 64 >> (tag(arg(b, 0)) - 8);
            (0, (1i128 << bits) - 1)
        }
        12 => (0, 1),
        _ => return false,
    };
    some(arg(b, 1)).is_some_and(|n| i128::from(num(n)) <= low)
        || some(arg(b, 2)).is_some_and(|n| i128::from(num(n)) >= high)
}
