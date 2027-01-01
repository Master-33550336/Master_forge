//! Construct examples by name, independent of wire field order and sum tags.
//! Reuse the declarations with test builders in place of the codec macros.
use mf_types::records::*;
use serde_json::Value as Json;

trait Example: Sized {
    fn example(v: &Json) -> Self;
}

macro_rules! scalar {
    ($ty:ty, $method:ident) => {
        impl Example for $ty {
            fn example(v: &Json) -> Self {
                v.$method().unwrap()
            }
        }
    };
}
impl Example for String {
    fn example(v: &Json) -> Self {
        v.as_str().unwrap().to_owned()
    }
}
scalar!(bool, as_bool);
scalar!(f64, as_f64);
scalar!(i64, as_i64);
scalar!(u64, as_u64);

impl Example for u32 {
    fn example(v: &Json) -> Self {
        v.as_u64().unwrap().try_into().unwrap()
    }
}
impl Example for False {
    fn example(v: &Json) -> Self {
        assert_eq!(v.as_bool(), Some(false));
        Self
    }
}
fn bytes(v: &Json) -> Vec<u8> {
    super::unhex(v.as_str().unwrap().strip_prefix("0x").unwrap())
}
impl Example for Box<[u8]> {
    fn example(v: &Json) -> Self {
        bytes(v).into()
    }
}
impl<const N: usize> Example for [u8; N] {
    fn example(v: &Json) -> Self {
        bytes(v).try_into().unwrap()
    }
}
impl<T: Example> Example for Box<T> {
    fn example(v: &Json) -> Self {
        Box::new(T::example(v))
    }
}
impl<T: Example> Example for Option<T> {
    fn example(v: &Json) -> Self {
        (!v.is_null()).then(|| T::example(v))
    }
}
impl<T: Example> Example for Vec<T> {
    fn example(v: &Json) -> Self {
        v.as_array().unwrap().iter().map(T::example).collect()
    }
}
impl<T: Example> Example for Set<T> {
    fn example(v: &Json) -> Self {
        Self(Vec::example(v))
    }
}
impl<T: Example> Example for NonEmpty<T> {
    fn example(v: &Json) -> Self {
        Self(Vec::example(v))
    }
}

macro_rules! literal {
    ($name:ident, $bytes:expr) => {
        impl Example for $name {
            fn example(v: &Json) -> Self {
                assert_eq!(v.as_str().unwrap().as_bytes(), $bytes);
                Self
            }
        }
    };
}
macro_rules! structure {
    ($name:ident, $version:expr, $count:literal, $($field:ident: $ty:ty),+ $(,)?) => {
        impl Example for $name {
            fn example(v: &Json) -> Self {
                let fields = v.as_object().unwrap();
                assert_eq!(fields.len(), [$(stringify!($field)),+].len(), stringify!($name));
                Self { $($field: <$ty>::example(&fields[stringify!($field)])),+ }
            }
        }
    };
}
macro_rules! alternatives {
    ($name:ident, $($tag:literal => $case:ident $(($arg:ident:$ty:ty))?),+ $(,)?) => {
        impl Example for $name {
            fn example(v: &Json) -> Self {
                match v.as_array().unwrap().as_slice() {
                    $([case $(, $arg)?] if case == stringify!($case) =>
                        Self::$case $((<$ty>::example($arg)))?,)+
                    _ => panic!("bad {} example: {v}", stringify!($name)),
                }
            }
        }
    };
}
macro_rules! messages {
    ($($name:ident => $schema:ident),+ $(,)?) => {
        pub(super) fn record(name: &str, v: &Json) -> Record {
            match name {
                $(stringify!($name) => {
                    Record::from($name::example(v))
                },)+
                _ => panic!("unknown record {name}"),
            }
        }
    };
}
include!("../../src/records/generated.rs");
