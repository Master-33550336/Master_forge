use super::*;
fn bits(d: DType, b: &[u8]) -> bool {
    b.len() == usize::from(d.bits().div_ceil(8)) && (d != DType::Bool || b[0] <= 1)
}
pub(super) fn number(d: DType, b: &[u8]) -> Option<i128> {
    if d.floating() || !bits(d, b) {
        return None;
    }
    let negative =
        matches!(d, DType::I8 | DType::I16 | DType::I32 | DType::I64) && b.last()? & 128 != 0;
    let mut padded = [if negative { 255 } else { 0 }; 16];
    padded[..b.len()].copy_from_slice(b);
    Some(i128::from_le_bytes(padded))
}
fn in_range(dtype: DType, b: &[u8], low: Option<i64>, high: Option<i64>) -> bool {
    if !bits(dtype, b) {
        return false;
    }
    if low.is_none() && high.is_none() {
        return true;
    }
    let n = if let Some(x) = number(dtype, b) {
        return low.is_none_or(|l| x >= i128::from(l)) && high.is_none_or(|h| x <= i128::from(h));
    } else {
        match dtype {
            DType::F64 => f64::from_le_bytes(b.try_into().unwrap()),
            DType::F32 => f32::from_le_bytes(b.try_into().unwrap()) as f64,
            DType::BF16 => {
                f32::from_bits(u32::from(u16::from_le_bytes(b.try_into().unwrap())) << 16) as f64
            }
            DType::F16 => {
                let x = u16::from_le_bytes(b.try_into().unwrap());
                let e = i32::from((x >> 10) & 31);
                let m = x & 1023;
                let y = match e {
                    31 if m != 0 => return false,
                    31 => f64::INFINITY,
                    0 => f64::from(m) * 2f64.powi(-24),
                    _ => f64::from(m + 1024) * 2f64.powi(e - 25),
                };
                if x & 32768 != 0 { -y } else { y }
            }
            _ => return false,
        }
    };
    !n.is_nan()
        && low.is_none_or(|l| n.floor() as i128 >= i128::from(l))
        && high.is_none_or(|h| n.ceil() as i128 <= i128::from(h))
}
pub(super) fn matches(spec: &SettingType, value: &Setting) -> bool {
    match (spec, value) {
        (SettingType::Number(d, lo, hi), Setting::Number(t, b)) => {
            d == t && in_range(*d, b, *lo, *hi)
        }
        (SettingType::Numbers(d), Setting::Numbers(t, v)) => {
            d == t && v.iter().all(|b| bits(*t, b))
        }
        (SettingType::Length(_), Setting::Length(_))
        | (SettingType::Axes, Setting::Axes(_))
        | (SettingType::Literal, Setting::Literal(_) | Setting::Common(_)) => true,
        _ => false,
    }
}
// A literal binds the shape at the use. For a fixed signature that
// shape is already known when checking the default.
fn literal_fits(value: &Setting, result: Option<&Type>) -> bool {
    let Some(t @ Type::Tensor(p, axes)) = result else {
        return true;
    };
    match value {
        Setting::Literal(bytes) => {
            let Element::Concrete(dtype) = p.element else {
                return false;
            };
            if axes.iter().all(|a| matches!(a.dim, Dim::Literal(_))) {
                return ports::literal(t, Some(bytes));
            }
            bytes
                .len()
                .is_multiple_of(usize::from(dtype.bits().div_ceil(8)))
                && (dtype != DType::Bool || bytes.iter().all(|b| *b <= 1))
        }
        Setting::Common(_) => matches!(p.element, Element::Variable(_)),
        _ => true,
    }
}
pub(super) fn valid_default(sig: &Signature, spec: &SettingType, value: &Setting) -> bool {
    let result = match sig.results.first() {
        Some(ResultRule::One(p) | ResultRule::Repeat(p, _)) => Some(&p.ty),
        _ => None,
    };
    matches(spec, value)
        && literal_fits(value, result)
        && match value {
            Setting::Axes(v) => v.iter().collect::<BTreeSet<_>>().len() == v.len(),
            Setting::Length(Dim::Literal(n)) => *n >= 0,
            _ => true,
        }
}
pub(super) fn check(
    m: &[u8],
    sig: &Signature,
    attr: &[u8],
    outputs: &[Port],
    scope: &Scope,
    entry: &[Constraint],
    child: bool,
) -> Result<Vec<Option<Setting>>> {
    let settings = items(field(attr, 0))
        .map(|x| some(x).map(decode::setting))
        .collect::<Vec<_>>();
    if settings.len() != sig.settings.len() {
        return Err(error("PortMismatch", "count"));
    }
    let invalid = error("SettingInvalid", "type");
    for ((spec, value), presence) in sig.settings.iter().zip(&settings).zip(items(field(m, 5))) {
        if let Some(value) = value {
            if !matches(spec, value) || !literal_fits(value, outputs.first().map(|p| &p.ty)) {
                return Err(invalid);
            }
            if let Setting::Length(d) = value {
                scope.check_axes(std::slice::from_ref(d), entry)?
            }
        } else if tag(presence) != 2 {
            return Err(invalid);
        }
    }
    if some(field(attr, 1)).is_some() && !child && tag(field(m, 13)) != 4 {
        return Err(invalid);
    }
    for value in settings.iter().flatten() {
        if let Setting::Axes(axes) = value
            && axes.iter().collect::<BTreeSet<_>>().len() != axes.len()
        {
            return Err(error("AxisRepeated", "axes"));
        }
    }
    Ok(settings)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn integer_limits_are_exact() {
        let spec = SettingType::Number(DType::U64, Some(2), Some(i64::MAX));
        let accepted = |x: u64| {
            matches(
                &spec,
                &Setting::Number(DType::U64, x.to_le_bytes().to_vec()),
            )
        };
        assert!(accepted(i64::MAX as u64));
        assert!(!accepted(1 << 63));
        assert!(!accepted(1));
        assert!(!matches(&spec, &Setting::Number(DType::U64, vec![2])));
        assert_eq!(number(DType::I8, &[255]), Some(-1));
        assert_eq!(number(DType::Bool, &[2]), None);
        assert!(!in_range(
            DType::F32,
            &f32::NAN.to_le_bytes(),
            Some(0),
            None
        ));
    }

    #[test]
    fn the_reader_requires_the_complete_setting_list() {
        let m = meaning("core.scalar/sqrt@1").unwrap().bytes();
        let sig = decode::signature(field(m, 4));
        let unexpected = tuple(&[&tuple(&[&boundary::unit(0)]), &boundary::unit(0)]);
        Value::read("attributes", &unexpected).unwrap();
        assert_eq!(
            check(m, &sig, &unexpected, &[], &Scope::default(), &[], false),
            Err(count())
        );
    }
}
