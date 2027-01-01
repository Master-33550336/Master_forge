//! Whole outputs against every legal cut, and outputs above the limit
//! against a second program that reads all rows. Documents are framed here.
use forge_decision_j3::{
    Document, Local, Plan, Registry, boolean,
    rows::{CutError, Kind, Whole},
    wire::LIMIT,
};
use std::{ops::Range, slice::from_ref};

fn frame(tag: u8, body: &[u8]) -> Vec<u8> {
    [&[tag][..], &(body.len() as u64).to_be_bytes(), body].concat()
}
fn text(s: &str) -> Vec<u8> {
    frame(b's', s.as_bytes())
}
fn int(n: usize) -> Vec<u8> {
    let raw = (n as u64).to_be_bytes();
    let first = raw.iter().position(|&b| b != 0).unwrap_or(7);
    let pad = usize::from(raw[first] >= 128);
    frame(b'i', &[&[0][..pad], &raw[first..]].concat())
}
fn dims(shape: &[usize]) -> Vec<u8> {
    frame(
        b'l',
        &shape.iter().flat_map(|&d| int(d)).collect::<Vec<_>>(),
    )
}
/// Supply the names in order.
fn map(fields: &[(&str, Vec<u8>)]) -> Vec<u8> {
    let body: Vec<u8> = fields
        .iter()
        .flat_map(|(k, v)| [text(k), v.clone()].concat())
        .collect();
    frame(b'm', &body)
}
fn tensor(dtype: &str, shape: &[usize], data: &[u8]) -> Vec<u8> {
    frame(
        b't',
        &[text(dtype), dims(shape), frame(b'y', data)].concat(),
    )
}
fn ids(shape: &[usize], values: &[i32]) -> Vec<u8> {
    let data: Vec<u8> = values.iter().flat_map(|v| v.to_le_bytes()).collect();
    tensor("int32", shape, &data)
}
fn floats(shape: &[usize], values: &[f32]) -> Vec<u8> {
    let data: Vec<u8> = values.iter().flat_map(|v| v.to_le_bytes()).collect();
    tensor("float32", shape, &data)
}
fn declaration(dtype: &str, shape: &[usize], domain: Option<usize>) -> Vec<u8> {
    let mut all = vec![("dtype", text(dtype)), ("shape", dims(shape))];
    if let Some(n) = domain {
        all.insert(0, ("domain", int(n)));
    }
    map(&all)
}

type Answer = (String, Vec<(String, String)>, Vec<Local>);

/// The judge on the uncut documents.
fn uncut(kind: Kind, d: &[u8], records: &[&[u8]], r: &[u8], y: &[u8]) -> Answer {
    match kind {
        Kind::Boolean => {
            let e = boolean::evaluate(d, records, r, y);
            (e.shared, vec![("bool@1".into(), e.own)], vec![e.outcome])
        }
        Kind::Discrete(checks) => {
            let plan = Plan::new(checks, records, Registry::Production);
            let r = Document::new(r);
            let e = plan.bind(&Document::new(d), &r).evaluate(&Document::new(y));
            let shared = e.shared.iter().map(|b| format!("{b:02x}")).collect();
            let own = (e.own.iter())
                .map(|(p, h)| (p.to_string(), h.clone()))
                .collect();
            (shared, own, e.outcomes)
        }
    }
}

fn every_cut(rows: usize) -> Vec<Vec<Range<usize>>> {
    if rows == 0 {
        return vec![vec![]];
    }
    (0..1usize << (rows - 1))
        .map(|bits| {
            let mut from = 0;
            let mut all = vec![];
            for to in 1..=rows {
                if to == rows || bits >> (to - 1) & 1 == 1 {
                    all.push(from..to);
                    from = to;
                }
            }
            all
        })
        .collect()
}

/// Every cut of an output that fits gives the answer and identity of the
/// uncut judge. Returns that answer.
fn same(kind: Kind, d: &[u8], records: &[&[u8]], r: &[u8], y: &[u8]) -> Vec<Local> {
    let want = uncut(kind, d, records, r, y);
    let whole = Whole::new(kind, d, records, r, y);
    for cuts in every_cut(whole.rows()) {
        let e = whole.evaluate(&cuts).unwrap();
        assert_eq!((e.shared, e.own, e.outcomes), want, "{kind:?} {cuts:?}");
    }
    want.2
}

struct Numbers(u64);
impl Numbers {
    fn below(&mut self, n: u64) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((self.0 >> 33) % n) as usize
    }
    fn one_in(&mut self, n: u64) -> bool {
        self.below(n) == 0
    }
}

/// Branches that a run reached. A run that misses one proves too little.
fn reached(seen: &[Local], want: &[&str]) {
    for b in want {
        assert!(seen.iter().any(|a| a.branch == *b), "{b} was never reached");
    }
}

fn kind(names: &[&str]) -> Kind {
    Kind::parse(names).unwrap()
}

#[test]
fn every_cut_of_a_selection_is_the_uncut_answer() {
    let mut n = Numbers(1);
    let mut seen = vec![];
    for case in 0..6000 {
        let top = case % 2 == 0;
        let (b, v) = (n.below(5), 1 + n.below(4));
        let k = if top { 1 + n.below(v as u64) } else { 1 };
        let mut scores: Vec<f32> = (0..b * v).map(|_| n.below(4) as f32).collect();
        if n.one_in(20) && !scores.is_empty() {
            let at = n.below(scores.len() as u64);
            scores[at] = f32::INFINITY;
        }
        // Mostly the true selection, sometimes another or an illegal one.
        let mut pick = |faults: u64| -> Vec<i32> {
            let mut all = vec![];
            for row in scores.chunks_exact(v) {
                let mut rank: Vec<usize> = (0..v).collect();
                rank.sort_by(|&i, &j| row[j].total_cmp(&row[i]).then(i.cmp(&j)));
                let mut ids: Vec<i32> = rank[..k].iter().map(|&i| i as i32).collect();
                if n.one_in(faults) {
                    let at = n.below(k as u64);
                    ids[at] = n.below(v as u64 + 1) as i32 - i32::from(n.one_in(9));
                }
                if k > 1 && n.one_in(faults) {
                    ids.swap(0, k - 1);
                }
                all.extend(ids);
            }
            all
        };
        let (r, y) = (pick(40), pick(3));
        let allow = match n.below(9) {
            0 => int(n.below(3)),
            1 => floats(&[], &[1.]),
            2 => floats(&[v], &vec![1.; v]),
            3 => floats(&[1, v], &vec![2.; v]),
            4 => floats(&[b, 1], &(0..b).map(|i| i as f32).collect::<Vec<_>>()),
            5 | 6 => {
                let mut a: Vec<f32> = (0..b * v).map(|_| n.below(3) as f32).collect();
                if n.one_in(9) && !a.is_empty() {
                    let at = n.below(a.len() as u64);
                    a[at] = -1.;
                }
                floats(&[b, v], &a)
            }
            // Shapes that no table of this size can take.
            7 => floats(&[b + 1, v], &vec![1.; (b + 1) * v]),
            _ => floats(&[1, 1, 1], &[1.]),
        };
        let source = ["certified", "empirical", "other"][n.below(13).min(2) * n.below(2)];
        let mut fields = vec![
            ("allow", allow),
            ("allowance_source", text(source)),
            ("ref_logits", floats(&[b, v], &scores)),
        ];
        if top {
            let k = if n.one_in(30) { v + 1 } else { k };
            fields.insert(2, ("k", int(k)));
            fields.insert(3, ("ordered", frame(b'b', &[n.below(2) as u8])));
        }
        if n.one_in(30) {
            fields.remove(n.below(fields.len() as u64));
        }
        let record = map(&fields);
        let shape = if top || n.one_in(3) {
            vec![b, k]
        } else {
            vec![b]
        };
        let declared = match n.below(25) {
            0 => vec![b + 1, k],
            1 => vec![],
            _ => shape.clone(),
        };
        let domain = [None, None, Some(v), Some(v + 1)][n.below(13) % 4];
        let d = declaration("int32", &declared, domain);
        let other = n.one_in(30).then(|| vec![1, b * k]);
        let answers = same(
            kind(&[if top { "topk" } else { "argmax" }]),
            &d,
            &[&record],
            &ids(other.as_ref().unwrap_or(&shape), &r),
            &ids(&shape, &y),
        );
        seen.extend(answers);
    }
    reached(&seen, &["q", "r0", "A1", "e0", "A2", "A3", "A4"]);
    for reason in ["IndexDomain", "DuplicateIndex"] {
        let reason = format!("Structural({reason})");
        assert!(seen.iter().any(|a| a.reason == reason));
    }
    for status in ["Pass", "Fail", "Inconclusive"] {
        assert!(seen.iter().any(|a| a.branch == "A4" && a.status == status));
    }
}

#[test]
fn every_cut_of_ids_is_the_uncut_answer() {
    let mut n = Numbers(2);
    let mut seen = vec![];
    for _ in 0..4000 {
        let shape = [vec![], vec![n.below(6)], vec![n.below(4), 2], vec![3, 0]][n.below(4)].clone();
        let size: usize = shape.iter().product();
        let r: Vec<i32> = (0..size).map(|_| n.below(40).min(3) as i32).collect();
        let mut y = r.clone();
        for v in &mut y {
            if n.one_in(5) {
                *v = n.below(7) as i32 - 1;
            }
        }
        let mut fields = vec![];
        if !n.one_in(3) {
            fields.push(("input_tol", int(1)));
            let mut m: Vec<f32> = (0..size).map(|_| n.below(5) as f32).collect();
            if n.one_in(12) && size > 0 {
                m[n.below(size as u64)] = -1.;
            }
            let other = vec![1; shape.len() + 1];
            let margin = if n.one_in(15) {
                floats(&other, &[1.])
            } else {
                floats(&shape, &m)
            };
            fields.push(("margin", margin));
        }
        let domain = [None, Some(3), Some(4), Some(9)][n.below(4)];
        let d = declaration("int32", &shape, domain);
        let y = if n.one_in(20) {
            ids(&[size, 1], &y)
        } else {
            ids(&shape, &y)
        };
        let record = map(&fields);
        seen.extend(same(
            kind(&["tokens"]),
            &d,
            &[&record],
            &ids(&shape, &r),
            &y,
        ));
    }
    reached(&seen, &["q", "T1", "n", "e0", "T2", "T3", "T4", "T5"]);
}

#[test]
fn every_cut_of_flags_is_the_uncut_answer() {
    let mut n = Numbers(3);
    let mut seen = vec![];
    for _ in 0..2000 {
        let shape = [vec![], vec![n.below(6)], vec![n.below(4), 2]][n.below(3)].clone();
        let size: usize = shape.iter().product();
        let r: Vec<u8> = (0..size).map(|_| n.below(2) as u8).collect();
        let mut y = r.clone();
        if n.one_in(2) && size > 0 {
            y[n.below(size as u64)] ^= 1;
        }
        let dtype = if n.one_in(10) { "uint8" } else { "bool" };
        let records: Vec<Vec<u8>> = match n.below(12) {
            0 => vec![map(&[("allow", int(1))])],
            1 => vec![b"junk".to_vec()],
            2 => vec![map(&[]), map(&[])],
            _ => vec![],
        };
        let records: Vec<_> = records.iter().map(Vec::as_slice).collect();
        let d = declaration("bool", &shape, None);
        let (r, y) = (tensor("bool", &shape, &r), tensor(dtype, &shape, &y));
        seen.extend(same(Kind::Boolean, &d, &records, &r, &y));
        seen.extend(same(Kind::Boolean, &d, &records, &y, &r));
    }
    reached(&seen, &["q", "r0", "n", "e0", "T3", "T4"]);
}

fn replay(key: usize) -> Vec<u8> {
    map(&[
        ("key", frame(b'l', &[int(0), int(key)].concat())),
        ("path", frame(b'l', &[])),
        ("rng", text("threefry2x32@1")),
        ("sampler", text("air.categorical_inverse_cdf@1")),
    ])
}

#[test]
fn every_cut_of_sampled_ids_is_the_uncut_answer() {
    let mut n = Numbers(4);
    let mut seen = vec![];
    for case in 0..6000 {
        let shape = [vec![], vec![n.below(6)], vec![n.below(4), 2]][n.below(3)].clone();
        let size: usize = shape.iter().product();
        let rows = if n.one_in(2) { 1 } else { size };
        let mut p = vec![];
        for _ in 0..rows {
            p.extend([[0.5, 0.25, 0.25], [1., 0., 0.], [0.25, 0., 0.75]][n.below(9).min(2)]);
            if n.one_in(30) {
                *p.last_mut().unwrap() = 0.875;
            }
        }
        let table = if rows == 1 && n.one_in(2) {
            floats(&[3], &p)
        } else {
            floats(&[rows, 3], &p)
        };
        let mut pick = |f: u64| -> Vec<i32> {
            (0..size)
                .map(|_| {
                    if n.one_in(f) {
                        n.below(5) as i32 - 1
                    } else {
                        0
                    }
                })
                .collect()
        };
        let (r, y) = (pick(30), pick(6));
        let mut counts = [0i32; 3];
        for &i in &y {
            if let Some(c) = usize::try_from(i).ok().and_then(|i| counts.get_mut(i)) {
                *c += 1;
            }
        }
        if n.one_in(3) {
            counts[n.below(3)] += 1;
        }
        let mut fields = vec![
            ("alpha", floats(&[], &[0.25])),
            ("cdf_allow", floats(&[], &[[0., 0.125, 1.][n.below(3)]])),
            ("counts", ids(&[3], &counts)),
            (
                "counts_of",
                text(["output", "separate", "other"][n.below(13) % 3]),
            ),
            ("ref_probs", table),
        ];
        if n.one_in(3) {
            fields.push(("ref_replay", replay(7)));
            fields.push(("replay", replay(7 + n.below(2))));
        }
        if n.one_in(20) {
            fields.remove(n.below(5));
        }
        let names: &[&str] = match case % 3 {
            0 => &["coupled-replay"],
            1 => &["rejection-screen"],
            _ => &["coupled-replay", "rejection-screen"],
        };
        // A name that belongs to the other check is unlisted for one alone.
        let fields: Vec<_> = fields
            .into_iter()
            .filter(|(k, _)| match *k {
                "alpha" | "counts" | "counts_of" => names.contains(&"rejection-screen"),
                "cdf_allow" | "replay" => names.contains(&"coupled-replay"),
                _ => true,
            })
            .collect();
        let d = declaration("int32", &shape, [None, Some(3), Some(4)][n.below(9) % 3]);
        seen.extend(same(
            kind(names),
            &d,
            &[&map(&fields)],
            &ids(&shape, &r),
            &ids(&shape, &y),
        ));
    }
    reached(
        &seen,
        &[
            "q", "s1", "c1", "u0", "w1", "s2", "s3", "w2", "w3", "w5", "w6",
        ],
    );
}

/// Documents that one part alone would read as sound.
#[test]
fn a_cut_repairs_no_document() {
    let scores = floats(&[3, 2], &[2., 1., 2., 1., 2., 1.]);
    let d = declaration("int32", &[3], None);
    let y = ids(&[3], &[0, 0, 0]);
    let argmax = kind(&["argmax"]);
    let base = |allow: Vec<u8>| map(&[("allow", allow), ("ref_logits", scores.clone())]);
    let reason = |records: &[&[u8]], d: &[u8]| same(argmax, d, records, &y, &y)[0].reason.clone();

    // Copies that agree in each row and differ in shape.
    let (a, b) = (
        base(floats(&[3, 2], &[1.; 6])),
        base(floats(&[1, 2], &[1.; 2])),
    );
    assert_eq!(reason(&[&a, &b], &d), "InvalidPolicy(allow)");
    // Copies that differ in the last row only.
    let c = base(floats(&[3, 2], &[1., 1., 1., 1., 1., 2.]));
    assert_eq!(reason(&[&a, &c], &d), "InvalidPolicy(allow)");
    // An allowance for three rows on a table of three words.
    assert_eq!(
        reason(&[&base(floats(&[3], &[1.; 3]))], &d),
        "InvalidPolicy(allow)"
    );
    // A declaration of another number of rows.
    let other = declaration("int32", &[1], None);
    assert_eq!(reason(&[&a], &other), "InvalidPolicy(shape)");
    // Counts next to a table with one row for each token.
    let screen = map(&[
        ("alpha", floats(&[], &[0.25])),
        ("counts", ids(&[2], &[3, 0])),
        ("counts_of", text("separate")),
        ("ref_probs", floats(&[3, 2], &[0.5; 6])),
    ]);
    let answer = same(kind(&["rejection-screen"]), &d, &[&screen], &y, &y);
    assert_eq!(answer[0].reason, "InvalidPolicy(counts)");
}

/// Two equal rows and one changed row. Votes of parts would drop the scope.
#[test]
fn facts_are_joined_before_scopes() {
    let d = declaration("int32", &[2], None);
    let record = map(&[
        ("allow", int(1)),
        ("allowance_source", text("certified")),
        ("ref_logits", floats(&[2, 2], &[1., 0., 1., 0.])),
    ]);
    let (r, y) = (ids(&[2], &[0, 0]), ids(&[2], &[0, 1]));
    let answer = same(kind(&["argmax"]), &d, &[&record], &r, &y);
    assert_eq!(
        (answer[0].status, answer[0].scope),
        ("Pass", "certified-uncertainty")
    );
}

#[test]
fn only_ordered_whole_rows_that_fit_are_a_cut() {
    let size = LIMIT / 4;
    let t = tensor("bool", &[8, size], &vec![1; 8 * size]);
    let d = declaration("bool", &[8, size], None);
    let whole = Whole::new(Kind::Boolean, &d, &[], &t, &t);
    assert_eq!(whole.cuts(), [0..4, 4..8]);
    #[allow(clippy::single_range_in_vec_init)]
    for cuts in [
        &[][..],
        &[0..4],
        &[1..4, 4..8],
        &[0..4, 5..8],
        &[0..4, 3..8],
        &[4..8, 0..4],
        &[0..4, 4..4, 4..8],
        &[0..4, 4..9],
        &[0..4, 4..8, 8..8],
    ] {
        assert_eq!(whole.evaluate(cuts), Err(CutError::Coverage), "{cuts:?}");
    }
    assert_eq!(whole.evaluate(&[0..5, 5..8]), Err(CutError::Size));
    assert_eq!(whole.evaluate(from_ref(&(0..8))), Err(CutError::Size));
    let a = whole.evaluate(&[0..4, 4..8]).unwrap();
    assert_eq!(a.outcomes[0].status, "Pass");
    assert_eq!(whole.evaluate(&[0..1, 1..4, 4..8]), Ok(a));
}

#[test]
fn an_output_without_rows_has_no_size() {
    let wide = 1 << 63;
    let none = floats(&[0, wide], &[]);
    let record = |k: &[(&'static str, Vec<u8>)]| {
        let allow = [("allow", none.clone())];
        map(&[&allow[..], k, &[("ref_logits", none.clone())]].concat())
    };
    for (kind, shape, rec) in [
        (kind(&["argmax"]), &[0][..], record(&[])),
        (kind(&["topk"]), &[0, wide], record(&[("k", int(wide))])),
    ] {
        let (d, y) = (declaration("int32", shape, None), ids(shape, &[]));
        let seen = same(kind, &d, &[&rec], &y, &y);
        assert_eq!(seen[0].reason, "NoObservations");
    }
}

/// 21 rows over 50,257 words. The second program reads every row itself.
#[test]
fn an_output_above_the_limit_is_decided_from_all_rows() {
    let (b, v) = (21, 50_257);
    let argmax = kind(&["argmax"]);
    let d = declaration("int32", &[b], None);
    let mut scores = vec![0f32; b * v];
    let best: Vec<usize> = (0..b).map(|i| (i * 7919 + 13) % v).collect();
    for (i, &at) in best.iter().enumerate() {
        scores[i * v + at] = 3.;
        scores[i * v + (at + 1) % v] = 2.;
    }
    let shift = |rows: &[usize], by: usize| -> Vec<i32> {
        (0..b)
            .map(|i| ((best[i] + if rows.contains(&i) { by } else { 0 }) % v) as i32)
            .collect()
    };
    let record = |scores: &[f32], allow: Vec<u8>| {
        map(&[
            ("allow", allow),
            ("allowance_source", text("certified")),
            ("ref_logits", floats(&[b, v], scores)),
        ])
    };
    let mut late = scores.clone();
    late[b * v - 1] = f32::INFINITY;
    let mut illegal = shift(&[], 0);
    illegal[20] = v as i32;
    type Case<'a> = (&'a [f32], Vec<u8>, Vec<i32>, Vec<i32>, (&'a str, &'a str));
    let cases: Vec<Case<'_>> = vec![
        (
            &scores,
            int(0),
            shift(&[], 0),
            shift(&[], 0),
            ("Pass", "exact"),
        ),
        // The second best word is one unit away. Two radii of 0.75 reach it.
        (
            &scores,
            int(0),
            shift(&[], 0),
            shift(&[20], 1),
            ("Fail", "Discrete"),
        ),
        (
            &scores,
            floats(&[], &[0.75]),
            shift(&[], 0),
            shift(&[3, 20], 1),
            ("Pass", "certified-uncertainty"),
        ),
        (
            &scores,
            int(1),
            shift(&[], 0),
            shift(&[20], 2),
            ("Fail", "Discrete"),
        ),
        (
            &scores,
            int(1),
            shift(&[20], 1),
            shift(&[0], 2),
            ("Inconclusive", "ReferenceInvalid"),
        ),
        (
            &scores,
            int(1),
            shift(&[], 0),
            illegal,
            ("Fail", "Structural(IndexDomain)"),
        ),
        (
            &late,
            int(1),
            shift(&[], 0),
            shift(&[], 0),
            ("Inconclusive", "InvalidPolicy(ref_logits)"),
        ),
    ];
    for (i, (s, allow, r, y, want)) in cases.into_iter().enumerate() {
        let rec = record(s, allow);
        let (r, y) = (ids(&[b], &r), ids(&[b], &y));
        let whole = Whole::new(argmax, &d, &[&rec], &r, &y);
        assert_eq!(whole.cuts(), [0..20, 20..21]);
        // The identity is the same as the one of the uncut judge, which
        // hashes this output and then refuses it for its size.
        let (shared, own, answer) = uncut(argmax, &d, &[&rec], &r, &y);
        assert_eq!(answer[0].reason, "InvalidPolicy(ref_logits)");
        #[allow(clippy::single_range_in_vec_init)]
        let all = [
            &[0..20, 20..21][..],
            &[0..1, 1..21],
            &[0..10, 10..11, 11..21],
        ];
        // The first case takes every cut. The others take one each in turn.
        for cuts in all.into_iter().skip(i % 3).take(if i == 0 { 3 } else { 1 }) {
            let e = whole.evaluate(cuts).unwrap();
            let o = &e.outcomes[0];
            assert_eq!((o.status, o.reason.as_str()), want, "{cuts:?}");
            assert_eq!((&e.shared, &e.own), (&shared, &own));
        }
        assert_eq!(whole.evaluate(from_ref(&(0..21))), Err(CutError::Size));
    }
}

#[test]
fn one_row_that_does_not_fit_keeps_its_refusal() {
    let v = LIMIT + 1;
    let record = map(&[
        ("allow", int(0)),
        ("ref_logits", floats(&[2, v], &vec![0.; 2 * v])),
    ]);
    let d = declaration("int32", &[2], None);
    let y = ids(&[2], &[0, 0]);
    let whole = Whole::new(kind(&["argmax"]), &d, &[&record], &y, &y);
    for cuts in every_cut(2) {
        let e = whole.evaluate(&cuts).unwrap();
        assert_eq!(e.outcomes[0].reason, "InvalidPolicy(ref_logits)");
    }
    let flat = tensor("bool", &[1, v], &vec![1; v]);
    let d = declaration("bool", &[1, v], None);
    let e = Whole::new(Kind::Boolean, &d, &[], &flat, &flat);
    let e = e.evaluate(&e.cuts()).unwrap();
    assert_eq!(e.outcomes[0].reason, "ReferenceInvalid");
}
