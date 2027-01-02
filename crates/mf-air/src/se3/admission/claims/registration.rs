//! Exercise definition, table and row order with complete digest closures.
use super::*;
use boundary::{sum, unit};

use super::field_changed as change;

pub(in crate::se3::admission) fn exchange_for(
    m: &[u8],
    earlier: bool,
    unused: bool,
) -> (Vec<u8>, usize) {
    exchange_with(m, earlier, unused, &[], None)
}

pub(in crate::se3::admission) fn exchange_with(
    m: &[u8],
    earlier: bool,
    unused: bool,
    extra: &[Record],
    attributes: Option<&[u8]>,
) -> (Vec<u8>, usize) {
    let meaning_record =
        Record::encode(Tag::Meaning, &items(m).skip(1).collect::<Vec<_>>()).unwrap();
    let zero = 0u64.to_le_bytes();
    let precision = tuple(&[&sum(0, &[&unit(1)]), &unit(0), &unit(0)]);
    let port = tuple(&[&sum(0, &[&precision, &zero]), &unit(0), &unit(0)]);
    let param = Record::encode(Tag::Parameter, &[&zero, &port]).unwrap();
    let input = tuple(&[&unit(1), param.digest(), &zero]);
    let node = |id: &Digest, inputs: &[u8]| {
        Record::encode(
            Tag::Node,
            &[
                id,
                &tuple(&[&port]),
                attributes.unwrap_or(&tuple(&[&zero, &unit(0)])),
                &zero,
                inputs,
            ],
        )
        .unwrap()
    };
    let sqrt = meaning("core.scalar/sqrt@1").unwrap();
    let bad = node(sqrt.digest(), &zero);
    let link = tuple(&[&unit(2), bad.digest(), &zero]);
    let row = node(
        meaning_record.digest(),
        &tuple(&[if earlier { &link } else { &input }]),
    );
    let output = tuple(&[&unit(2), row.digest(), &zero]);
    let region = Record::encode(
        Tag::Region,
        &[
            &tuple(&[&port]),
            &tuple(&[&zero, &zero]),
            &zero,
            &zero,
            &zero,
            &tuple(&[&tuple(&[&unit(0)]), &zero]),
            &tuple(&[&tuple(&[&port, if unused { &input } else { &output }])]),
        ],
    )
    .unwrap();
    let root = *region.digest();
    let mut records = vec![meaning_record, row, param, region, bad, sqrt.clone()];
    records.extend_from_slice(extra);
    let mut exchange = assemble(root, &records).unwrap();
    if unused {
        exchange
            .entries
            .insert((Tag::Meaning, *records[0].digest()), m);
    }
    let bytes = exchange.encode();
    let offset = if unused {
        0
    } else {
        let row = records[1].bytes();
        bytes.windows(row.len()).position(|w| w == row).unwrap()
    };
    (bytes, offset)
}
pub(in crate::se3::admission) fn refusal(m: &[u8], earlier: bool, unused: bool) -> (Error, usize) {
    let (bytes, offset) = exchange_for(m, earlier, unused);
    let pin = Pin::new(PROFILE, Some(*schema()), Codec::Se3).unwrap();
    let error = read_regions(&bytes, &[pin], &Approvals::default()).unwrap_err();
    assert_eq!(read_program(&bytes, &[pin]).unwrap_err(), error);
    (error, offset)
}

pub(super) fn unsupported_at_row(m: &[u8]) {
    let (e, at) = refusal(m, false, false);
    assert_eq!(
        (e.name, e.reason, e.offset),
        ("Unsupported", "operation", at)
    );
}

pub(in crate::se3::admission) fn changed_builtin() -> Vec<u8> {
    let m = meaning("core.scalar/sqrt@1").unwrap().bytes();
    change(m, 12, &change(field(m, 12), 0, b"Different arithmetic"))
}

#[test]
fn registration_uses_the_digest_at_the_row() {
    unsupported_at_row(&changed_builtin());
}

#[test]
fn earlier_row_error_precedes_an_unknown_operation() {
    let (e, _) = refusal(&changed_builtin(), true, false);
    assert_eq!((e.name, e.reason), ("PortMismatch", "count"));
}

#[test]
fn unused_meaning_is_surplus_before_definition_checks() {
    let (e, _) = refusal(&changed_builtin(), false, true);
    assert_eq!((e.name, e.reason), ("Surplus", "entry"));
}

#[test]
fn new_definitions_still_check_rule_dependencies_and_claims() {
    let m = change(
        meaning("core.tensor/reshape@1").unwrap().bytes(),
        1,
        b"example",
    );
    let table = arg(field(&m, 6), 0);
    for (bad, reason) in [
        (
            change(&m, 6, &sum(3, &[&change(table, 1, &tuple(&[]))])),
            "rule",
        ),
        (change(&m, 16, &tuple(&[])), "dependencies"),
        (change(&m, 8, &change(field(&m, 8), 1, &[1])), "claim"),
    ] {
        let (e, _) = refusal(&bad, false, false);
        assert_eq!((e.name, e.reason), ("DefinitionInvalid", reason));
    }
}

fn table(argument: &[u8], count: &[u8]) -> Vec<u8> {
    let m = meaning("core.tensor/reshape@1").unwrap().bytes();
    let gives = sum(2, &[&unit(3)]);
    let emit = sum(4, &[count, &tuple(&[argument])]);
    let t = tuple(&[&1u64.to_le_bytes(), &tuple(&[&gives, &emit])]);
    let m = change(m, 6, &sum(3, &[&t]));
    if tag(argument) == 0 {
        return m;
    }
    // The copy body ties its input and output elements. A scalar argument
    // therefore requires that very dtype for every signature assignment.
    let sig = field(&m, 4);
    let var = change(field(field(sig, 0), 0), 0, &tuple(&[arg(argument, 0)]));
    change(&m, 4, &change(sig, 0, &tuple(&[&var])))
}

fn int(k: i64) -> Vec<u8> {
    sum(0, &[&k.to_le_bytes()])
}

#[test]
fn typed_table_without_a_view_reaches_the_row() {
    let arg = sum(1, &[&unit(4), &int(0)]);
    let m = table(&arg, &unit(0));
    unsupported_at_row(&m);
    let original = meaning("core.tensor/reshape@1").unwrap().bytes();
    let unbound = change(&m, 4, field(original, 4));
    let (e, _) = refusal(&unbound, false, false);
    assert_eq!((e.name, e.reason), ("DefinitionInvalid", "binders"));
}

#[test]
fn computed_count_is_checked_before_the_use() {
    let arg = sum(1, &[&unit(4), &int(0)]);
    let count = |n| sum(1, &[&sum(15, &[&int(n), &int(0)])]);
    unsupported_at_row(&table(&arg, &count(1)));
    for n in [0, 2, 65537] {
        let (e, _) = refusal(&table(&arg, &count(n)), false, false);
        assert_eq!((e.name, e.reason), ("PortMismatch", "count"));
    }
}

pub(in crate::se3::admission) fn view(extent: i64, high: i64) -> Vec<u8> {
    // The only input has exactly two elements. The sole setting is its stride.
    let digit = sum(27, &[&int(extent), &sum(2, &[&0u64.to_le_bytes()])]);
    let group = sum(5, &[&unit(2), &tuple(&[&digit])]);
    let groups = sum(5, &[&sum(3, &[&unit(2)]), &tuple(&[&group])]);
    let view = sum(0, &[&0u64.to_le_bytes(), &groups]);
    let m = table(&view, &unit(0));
    let sig = field(&m, 4);
    let x = arg(field(field(sig, 1), 0), 0);
    let axis = tuple(&[&sum(1, &[&2i64.to_le_bytes()]), &unit(1)]);
    let tensor = sum(0, &[arg(field(x, 0), 0), &tuple(&[&axis])]);
    let operand = sum(0, &[&change(x, 0, &tensor)]);
    let slot = sum(
        0,
        &[
            &unit(4),
            &sum(1, &[&0i64.to_le_bytes()]),
            &sum(1, &[&high.to_le_bytes()]),
        ],
    );
    let sig = change(&change(sig, 1, &tuple(&[&operand])), 3, &tuple(&[&slot]));
    change(&change(&m, 4, &sig), 5, &tuple(&[&unit(0)]))
}

#[test]
fn every_admitted_stride_fits() {
    unsupported_at_row(&view(2, 1));
}
#[test]
fn only_the_last_admitted_stride_is_outside() {
    let (e, _) = refusal(&view(2, 2), false, false);
    assert_eq!((e.name, e.reason), ("DefinitionInvalid", "rule"));
}
#[test]
fn empty_view_has_no_last_coordinate() {
    unsupported_at_row(&view(0, 2));
}

#[test]
fn generated_count_lists_cover_the_declared_setting_range() {
    // Section 13.4. Only the second setting generates an oversized list.
    let slot = sum(
        0,
        &[
            &unit(11),
            &sum(1, &[&1i64.to_le_bytes()]),
            &sum(1, &[&2i64.to_le_bytes()]),
        ],
    );
    let record = |base| {
        let end = sum(15, &[&int(base), &sum(2, &[&0u64.to_le_bytes()])]);
        let count = sum(10, &[&sum(6, &[&end])]);
        let m = table(&sum(1, &[&unit(4), &int(0)]), &sum(1, &[&count]));
        let sig = field(&m, 4);
        let result = arg(field(field(sig, 2), 0), 0);
        let repeat = sum(2, &[result, &count]);
        let sig = change(&change(sig, 2, &tuple(&[&repeat])), 3, &tuple(&[&slot]));
        change(&change(&m, 4, &sig), 5, &tuple(&[&unit(0)]))
    };
    unsupported_at_row(&record(254));
    let (e, _) = refusal(&record(255), false, false);
    assert_eq!((e.name, e.reason), ("LimitExceeded", "count or length"));
}

#[test]
fn reached_bit_slices_have_distinct_definition_refusals() {
    for (x, i, n, expected) in [
        (1, 64, 1, "BitStartOutside"),
        (1, 64, 0, "BitStartOutside"),
        (1, 63, 2, "BitCountOutside"),
        (1, 0, 65, "BitCountOutside"),
        (-1, -1, -1, "NegativeBitField"),
        (1, -1, -1, "NegativeBitStart"),
        (1, 0, -1, "NegativeBitCount"),
        (1, 63, 1, "Unsupported"),
        (1, 63, 0, "Unsupported"),
        (1, 0, 64, "Unsupported"),
        (63, 1, 1, "Unsupported"),
        (63, 2, 1, "Unsupported"),
    ] {
        let expr = sum(26, &[&int(x), &int(i), &int(n)]);
        let m = table(&sum(1, &[&unit(4), &expr]), &unit(0));
        assert_eq!(refusal(&m, false, false).0.name, expected, "{x} {i} {n}");
    }
}
#[test]
fn fixed_data_arity_precedes_dependencies() {
    let m = meaning("core.tensor/reshape@1").unwrap().bytes();
    let sig = field(m, 4);
    let one = field(field(sig, 2), 0);
    let bad = change(
        &change(m, 4, &change(sig, 2, &tuple(&[one, one]))),
        16,
        &tuple(&[]),
    );
    let (e, _) = refusal(&bad, false, false);
    assert_eq!((e.name, e.reason), ("PortMismatch", "count"));
}
#[test]
fn arity_needs_a_closed_count() {
    let open = Some(Setting::Length(Dim::Length(0)));
    assert_eq!(
        table::arity(&Expr::Setting(0), &[open]),
        Err(error("PortMismatch", "open count").site(RuleSite::Check("open count")))
    );
}

#[test]
fn local_proof_stops_keep_the_entry_offset_and_prior_checks() {
    let m = view(2, 2);
    let (bytes, _) = exchange_for(&m, false, false);
    let pin = Pin::new(PROFILE, Some(*schema()), Codec::Se3).unwrap();
    let rights = Approvals::default();
    let mut reader = ProofReader::default();
    let (error, _) = refusal(&m, false, false);
    let offset = bytes.windows(m.len()).position(|w| w == m).unwrap();
    let emit = field(field(arg(field(&m, 6), 0), 1), 1);
    let view = field(arg(emit, 1), 0);
    assert_eq!(
        error.offset,
        offset + (view.as_ptr() as usize - m.as_ptr() as usize)
    );
    reader.set_budget(Some(0));
    assert_eq!(
        reader.read_regions(&bytes, &[pin], &rights),
        Err(ProofError::UndecidedWithinBudget { offset })
    );
    let (missing, _) = exchange_for(&m, false, true);
    assert!(
        matches!(reader.read_regions(&missing,&[pin],&rights),Err(ProofError::Format{error,..}) if (error.name,error.reason)==("Dangling","digest"))
    );
    let (surplus, _) = exchange_for(&changed_builtin(), false, true);
    assert!(
        matches!(reader.read_regions(&surplus,&[pin],&rights),Err(ProofError::Format{error,..}) if error.name=="Surplus")
    );
    reader.set_budget(None);
    assert_eq!(
        reader.read_program(&bytes, &[pin], &rights).unwrap_err(),
        ProofError::Format {
            error,
            passes_with_larger_budget: false
        }
    );
}

fn group_shape(minimum: u64) {
    let m = changed_builtin();
    let numeric = sum(1, &[&sum(10, &[&unit(3)])]);
    let m = change(&m, 10, &numeric);
    definition(&m).unwrap();
    let group = sum(1, &[&minimum.to_le_bytes()]);
    let sig = change(field(&m, 4), 2, &tuple(&[&group]));
    let m = change(&m, 4, &sig);
    assert_eq!(definition(&m).unwrap_err(), invalid("rule"));
}

#[test]
fn group_shape_optional() {
    group_shape(0)
}

#[test]
fn group_shape_required() {
    group_shape(1)
}

#[test]
fn group_shape_two_required() {
    group_shape(2)
}

#[test]
fn declared_shape_of_an_explicit_primitive_result() {
    let m = meaning("core.scalar/add@1").unwrap().bytes();
    assert_eq!(tag(field(m, 10)), 0);
    let reduction = sum(1, &[&sum(10, &[&unit(3)])]);
    definition(&change(m, 10, &reduction)).unwrap();
}
