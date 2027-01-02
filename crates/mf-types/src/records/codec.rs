//! Bounded primitives shared by every contract. A child sees only its field.
use crate::Reason;

pub(super) trait Value: Sized {
    fn read(bytes: &[u8], depth: usize) -> Result<Self, Reason>;
    fn write(&self, w: &mut Writer, depth: usize) -> Result<(), Reason>;
}

pub(super) fn descend(depth: usize) -> Result<usize, Reason> {
    depth.checked_sub(1).ok_or(Reason::Depth)
}

pub(super) fn encode<T: Value>(v: &T, limit: usize, depth: usize) -> Result<Vec<u8>, Reason> {
    let mut w = Writer {
        out: Vec::new(),
        limit,
    };
    v.write(&mut w, depth)?;
    Ok(w.out)
}

pub(super) struct Writer {
    out: Vec<u8>,
    limit: usize,
}

impl Writer {
    pub(super) fn put(&mut self, bytes: &[u8]) -> Result<(), Reason> {
        if bytes.len() > self.limit - self.out.len() {
            return Err(Reason::Size);
        }
        self.out
            .try_reserve(bytes.len())
            .map_err(|_| Reason::Size)?;
        self.out.extend_from_slice(bytes);
        Ok(())
    }
    pub(super) fn count(&mut self, n: usize) -> Result<(), Reason> {
        self.put(&(n as u64).to_le_bytes())
    }
    // Backpatch the length so nesting does not require a buffer per level.
    pub(super) fn field<T: Value>(&mut self, v: &T, depth: usize) -> Result<(), Reason> {
        let at = self.out.len();
        self.count(0)?;
        v.write(self, depth)?;
        let n = (self.out.len() - at - 8) as u64;
        self.out[at..at + 8].copy_from_slice(&n.to_le_bytes());
        Ok(())
    }
    pub(super) fn version(&mut self, name: &str) -> Result<(), Reason> {
        self.count(name.len())?;
        self.put(name.as_bytes())
    }
}

fn word(input: &mut &[u8]) -> Result<usize, Reason> {
    let (n, rest) = input.split_first_chunk::<8>().ok_or(Reason::Malformed)?;
    *input = rest;
    usize::try_from(u64::from_le_bytes(*n)).map_err(|_| Reason::Size)
}

pub(super) struct Fields<'a> {
    bytes: &'a [u8],
    count: usize,
}

impl<'a> Fields<'a> {
    pub(super) fn new(mut bytes: &'a [u8]) -> Result<Self, Reason> {
        let count = word(&mut bytes)?;
        if count > bytes.len() / 8 {
            return Err(Reason::Count);
        }
        Ok(Self { bytes, count })
    }
    pub(super) fn exact(bytes: &'a [u8], count: usize) -> Result<Self, Reason> {
        let fields = Self::new(bytes)?;
        if fields.count != count {
            return Err(Reason::Count);
        }
        Ok(fields)
    }
    pub(super) fn take(&mut self) -> Result<&'a [u8], Reason> {
        self.count = self.count.checked_sub(1).ok_or(Reason::Missing)?;
        let n = word(&mut self.bytes)?;
        self.bytes.split_off(..n).ok_or(Reason::Malformed)
    }
    pub(super) fn field<T: Value>(&mut self, depth: usize) -> Result<T, Reason> {
        T::read(self.take()?, depth)
    }
    pub(super) fn end(&mut self) -> Result<(), Reason> {
        if self.count != 0 || !self.bytes.is_empty() {
            return Err(Reason::Surplus);
        }
        Ok(())
    }
}

pub(super) fn tag(bytes: &[u8]) -> Result<(u32, &[u8]), Reason> {
    let (head, rest) = bytes.split_first_chunk::<4>().ok_or(Reason::Malformed)?;
    Ok((u32::from_le_bytes(*head), rest))
}

macro_rules! integer {
    ($ty:ty) => {
        impl Value for $ty {
            fn read(bytes: &[u8], _: usize) -> Result<Self, Reason> {
                Ok(Self::from_le_bytes(
                    bytes.try_into().map_err(|_| Reason::Malformed)?,
                ))
            }
            fn write(&self, w: &mut Writer, _: usize) -> Result<(), Reason> {
                w.put(&self.to_le_bytes())
            }
        }
    };
}
integer!(u32);
integer!(u64);
integer!(i64);

impl Value for f64 {
    fn read(b: &[u8], d: usize) -> Result<Self, Reason> {
        let x = Self::from_bits(u64::read(b, d)?);
        x.is_finite().then_some(x).ok_or(Reason::Malformed)
    }
    fn write(&self, w: &mut Writer, d: usize) -> Result<(), Reason> {
        if !self.is_finite() {
            return Err(Reason::Malformed);
        }
        self.to_bits().write(w, d)
    }
}
impl Value for bool {
    fn read(b: &[u8], _: usize) -> Result<Self, Reason> {
        match b {
            [0] => Ok(false),
            [1] => Ok(true),
            _ => Err(Reason::Malformed),
        }
    }
    fn write(&self, w: &mut Writer, _: usize) -> Result<(), Reason> {
        w.put(&[u8::from(*self)])
    }
}
impl<const N: usize> Value for [u8; N] {
    fn read(b: &[u8], _: usize) -> Result<Self, Reason> {
        b.try_into().map_err(|_| Reason::Malformed)
    }
    fn write(&self, w: &mut Writer, _: usize) -> Result<(), Reason> {
        w.put(self)
    }
}
impl Value for String {
    fn read(b: &[u8], _: usize) -> Result<Self, Reason> {
        Ok(std::str::from_utf8(b)
            .map_err(|_| Reason::Malformed)?
            .to_owned())
    }
    fn write(&self, w: &mut Writer, _: usize) -> Result<(), Reason> {
        w.put(self.as_bytes())
    }
}
impl Value for Box<[u8]> {
    fn read(b: &[u8], _: usize) -> Result<Self, Reason> {
        Ok(b.into())
    }
    fn write(&self, w: &mut Writer, _: usize) -> Result<(), Reason> {
        w.put(self)
    }
}
impl<T: Value> Value for Option<T> {
    fn read(b: &[u8], depth: usize) -> Result<Self, Reason> {
        let d = descend(depth)?;
        let (tag, b) = tag(b)?;
        if tag > 1 {
            return Err(Reason::UnknownEnum);
        }
        let mut f = Fields::exact(b, tag as usize)?;
        let v = if tag == 0 { None } else { Some(f.field(d)?) };
        f.end()?;
        Ok(v)
    }
    fn write(&self, w: &mut Writer, depth: usize) -> Result<(), Reason> {
        let d = descend(depth)?;
        let tag = u32::from(self.is_some());
        tag.write(w, d)?;
        w.count(tag as usize)?;
        if let Some(v) = self {
            w.field(v, d)?;
        }
        Ok(())
    }
}

/// Elements must already be in strictly increasing encoded byte order.
#[derive(Clone, Debug, PartialEq)]
pub struct Set<T>(pub Vec<T>);
/// Both encoding and decoding check the lower bound.
#[derive(Clone, Debug, PartialEq)]
pub struct NonEmpty<T>(pub Vec<T>);

fn read_list<T: Value>(b: &[u8], depth: usize, set: bool) -> Result<Vec<T>, Reason> {
    let d = descend(depth)?;
    let mut f = Fields::new(b)?;
    let mut previous = None;
    let mut out = Vec::new();
    while f.count != 0 {
        let item = f.take()?;
        if set && previous.is_some_and(|p| p >= item) {
            return Err(Reason::Malformed);
        }
        previous = Some(item);
        let v = T::read(item, d)?;
        out.try_reserve(1).map_err(|_| Reason::Size)?;
        out.push(v);
    }
    f.end()?;
    Ok(out)
}

fn write_list<T: Value>(
    values: &[T],
    w: &mut Writer,
    depth: usize,
    set: bool,
) -> Result<(), Reason> {
    let d = descend(depth)?;
    w.count(values.len())?;
    let mut previous: Option<std::ops::Range<usize>> = None;
    for v in values {
        let start = w.out.len() + 8;
        w.field(v, d)?;
        let current = start..w.out.len();
        if set && previous.is_some_and(|p| w.out[p] >= w.out[current.clone()]) {
            return Err(Reason::Malformed);
        }
        previous = Some(current);
    }
    Ok(())
}

impl<T: Value> Value for Vec<T> {
    fn read(b: &[u8], d: usize) -> Result<Self, Reason> {
        read_list(b, d, false)
    }
    fn write(&self, w: &mut Writer, d: usize) -> Result<(), Reason> {
        write_list(self, w, d, false)
    }
}
impl<T: Value> Value for Set<T> {
    fn read(b: &[u8], d: usize) -> Result<Self, Reason> {
        read_list(b, d, true).map(Self)
    }
    fn write(&self, w: &mut Writer, d: usize) -> Result<(), Reason> {
        write_list(&self.0, w, d, true)
    }
}
impl<T> NonEmpty<T> {
    pub(super) fn read_required(b: &[u8], d: usize, empty: Reason) -> Result<Self, Reason>
    where
        T: Value,
    {
        let values = Vec::read(b, d)?;
        if values.is_empty() {
            return Err(empty);
        }
        Ok(Self(values))
    }
}
impl<T: Value> Value for NonEmpty<T> {
    fn read(b: &[u8], d: usize) -> Result<Self, Reason> {
        Self::read_required(b, d, Reason::Count)
    }
    fn write(&self, w: &mut Writer, d: usize) -> Result<(), Reason> {
        if self.0.is_empty() {
            return Err(Reason::Count);
        }
        self.0.write(w, d)
    }
}

impl<T: Value> Value for Box<T> {
    fn read(b: &[u8], depth: usize) -> Result<Self, Reason> {
        T::read(b, depth).map(Box::new)
    }
    fn write(&self, w: &mut Writer, depth: usize) -> Result<(), Reason> {
        (**self).write(w, depth)
    }
}
