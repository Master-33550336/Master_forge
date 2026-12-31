//! The 40-row attention block used by the reader and storage measurements.
use mf_air::{AirBuilder, Dim, Op, Type, registry};
pub fn stack(blocks: usize, len: Dim) -> (AirBuilder, usize) {
    let mut b = AirBuilder::new();
    let mut weight = 0;
    let mut x = b.op(
        Op::builtin("input", Type::f32([len.clone(), Dim::Lit(16)]), 0),
        &[],
    );
    for _ in 0..blocks {
        let w = Dim::Lit(16);
        let h = Dim::Lit(32);
        let mut row = |name: &str, dims: &[&Dim], setting, args: &[usize]| {
            let ty = Type::f32(dims.iter().map(|d| (*d).clone()).collect::<Vec<_>>());
            let word = if name == "weight" {
                weight += 1;
                weight
            } else {
                setting
            };
            b.op(
                Op::new(registry::lookup(name, 1).unwrap().clone(), ty, [word, 0]),
                args,
            )
        };
        let norm = |row: &mut dyn FnMut(&str, &[&Dim], u32, &[usize]) -> usize, x| {
            let s = row("square", &[&len, &w], 0, &[x]);
            let z = row("const", &[&len], 0, &[]);
            let m = row("reduce_sum", &[&len], 2, &[s, z]);
            let r = row("sqrt", &[&len], 0, &[m]);
            let r = row("broadcast", &[&len, &w], 2, &[r]);
            row("div", &[&len, &w], 0, &[x, r])
        };
        let linear = |row: &mut dyn FnMut(&str, &[&Dim], u32, &[usize]) -> usize, x, i, o| {
            let a = row("weight", &[i, o], 0, &[]);
            let z = row("const", &[&len, o], 0, &[]);
            row("matmul", &[&len, o], 0, &[x, a, z])
        };
        let a = norm(&mut row, x);
        let [q, k, v] = std::array::from_fn(|_| linear(&mut row, a, &w, &w));
        let kt = row("transpose", &[&w, &len], 1, &[k]);
        let z = row("const", &[&len, &len], 0, &[]);
        let s = row("matmul", &[&len, &len], 0, &[q, kt, z]);
        let e = row("exp", &[&len, &len], 0, &[s]);
        let z = row("const", &[&len], 0, &[]);
        let t = row("reduce_sum", &[&len], 2, &[e, z]);
        let t = row("broadcast", &[&len, &len], 2, &[t]);
        let p = row("div", &[&len, &len], 0, &[e, t]);
        let z = row("const", &[&len, &w], 0, &[]);
        let a = row("matmul", &[&len, &w], 0, &[p, v, z]);
        x = row("add", &[&len, &w], 0, &[x, a]);
        let m = norm(&mut row, x);
        let u = linear(&mut row, m, &w, &h);
        let g = row("exp", &[&len, &h], 0, &[u]);
        let m = linear(&mut row, g, &h, &w);
        x = row("add", &[&len, &w], 0, &[x, m]);
    }
    let r = b.region(&[], &[x]);
    (b, r)
}
