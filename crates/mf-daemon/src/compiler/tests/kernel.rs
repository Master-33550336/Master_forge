use super::{
    super::{BinaryGuard, GuardError, Kernel, Operand},
    se3,
};
use mf_air::v3_types::DType;

const DEVICE: se3::Digest = [5; 32];
const FAST: Kernel = Kernel::Vector {
    lanes: 4,
    alignment: 16,
};

fn args() -> [Operand<'static>; 3] {
    [0, 32, 64].map(|offset| Operand {
        device: DEVICE,
        dtype: DType::F32,
        shape: &[2, 4],
        byte_strides: &[16, 4],
        offset,
        capacity: 32,
        writable: offset == 64,
    })
}

fn guard<'a>(data: &'a [u8]) -> BinaryGuard<'a> {
    BinaryGuard {
        operation: "core.tensor/add@1",
        shape: &[2, 4],
        device: DEVICE,
        pool: data,
        base_alignment: 16,
    }
}

#[test]
fn check_every_shape_stride_alignment_and_type_before_selection() {
    let guard = guard(&[0; 132]);
    for i in 0..3 {
        let mut v = args();
        v[i].shape = &[4, 2];
        assert_eq!(
            guard.choose(&v, Some(FAST), |_, _| true),
            Err(GuardError::Shape)
        );
        let mut v = args();
        v[i].byte_strides = &[4, 8];
        assert_eq!(
            guard.choose(&v, Some(FAST), |_, _| true),
            Err(GuardError::Stride)
        );
        let mut v = args();
        v[i].offset = 97;
        assert_eq!(
            guard.choose(&v, Some(FAST), |_, _| true),
            Err(GuardError::Alignment)
        );
        let mut v = args();
        v[i].dtype = DType::I32;
        assert_eq!(
            guard.choose(&v, Some(FAST), |_, _| true),
            Err(GuardError::Type)
        );
    }
}

#[test]
fn reject_overlap_and_bound_every_access() {
    let guard = guard(&[0; 128]);
    for (i, j) in [(0, 1), (0, 2), (1, 2)] {
        let mut v = args();
        v[j].offset = v[i].offset + 16;
        assert_eq!(
            guard.choose(&v, Some(FAST), |_, _| true),
            Err(GuardError::Overlap)
        );
    }
    let mut v = args();
    v[2].writable = false;
    assert_eq!(
        guard.choose(&v, None, |_, _| true),
        Err(GuardError::ReadOnly)
    );
    for i in 0..3 {
        let mut v = args();
        v[i].capacity = 31;
        assert_eq!(guard.choose(&v, None, |_, _| true), Err(GuardError::Span));
        for bad in [112, u64::MAX - 3] {
            let mut v = args();
            v[i].offset = bad;
            assert_eq!(guard.choose(&v, None, |_, _| true), Err(GuardError::Span));
        }
    }
    assert_eq!(
        guard.choose(&args()[..2], None, |_, _| true),
        Err(GuardError::Count)
    );
}

#[test]
fn only_a_reported_device_can_support_either_choice() {
    let g = guard(&[0; 128]);
    let mut v = args();
    assert_eq!(
        g.choose(&v, Some(FAST), |_, _| false),
        Err(GuardError::Support)
    );
    for i in 0..3 {
        v[i].device = [9; 32];
        assert_eq!(
            g.choose(&v, Some(FAST), |_, _| true),
            Err(GuardError::Device)
        );
        v[i].device = DEVICE;
    }
    let mut checked = Vec::new();
    let pick = g.choose(&v, Some(FAST), |device, kernel| {
        checked.push((device, kernel));
        kernel == Kernel::Plain
    });
    assert_eq!(checked, [(DEVICE, FAST), (DEVICE, Kernel::Plain)]);
    assert_eq!(pick, Ok(Kernel::Plain));
    assert_eq!(
        g.choose(&v, Some(FAST), |device, k| device == DEVICE && k == FAST),
        Ok(FAST)
    );
    v[2].offset = 84;
    assert_eq!(g.choose(&v, Some(FAST), |_, _| true), Ok(Kernel::Plain));
    assert_eq!(
        g.choose(&v, Some(FAST), |_, k| k == FAST),
        Err(GuardError::Support)
    );
}

#[test]
fn fast_path_checks_words_and_vector_premises() {
    let mut pool = [0; 128];
    for word in [f32::NEG_INFINITY, f32::NAN] {
        for offset in [28, 60] {
            pool[offset..offset + 4].copy_from_slice(&word.to_le_bytes());
            assert_eq!(
                guard(&pool).choose(&args(), Some(FAST), |_, _| true),
                Ok(Kernel::Plain)
            );
            pool[offset..offset + 4].fill(0);
        }
    }
    let mut g = guard(&pool);
    for (lanes, alignment) in [(3, 16), (0, 16), (4, 0), (4, 32)] {
        assert_eq!(
            g.choose(
                &args(),
                Some(Kernel::Vector { lanes, alignment }),
                |_, _| true
            ),
            Ok(Kernel::Plain)
        );
    }
    g.operation = "core.tensor/matmul@1";
    assert_eq!(
        g.choose(&args(), Some(FAST), |_, _| true),
        Err(GuardError::Operation)
    );
}

#[test]
fn empty_views_require_no_read_and_huge_shapes_never_wrap() {
    let mut g = guard(&[]);
    g.shape = &[0, 4];
    let mut v = args();
    for item in &mut v {
        item.shape = g.shape;
        item.offset = 0;
        item.capacity = 0;
    }
    assert_eq!(g.choose(&v, Some(FAST), |_, _| true), Ok(Kernel::Plain));
    g.shape = &[u64::MAX, 4];
    for item in &mut v {
        item.shape = g.shape;
    }
    assert_eq!(g.choose(&v, None, |_, _| true), Err(GuardError::Span));
}
