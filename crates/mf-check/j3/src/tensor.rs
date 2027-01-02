//! Packed tensors of already decoded documents. No value is expanded here.
use crate::wire::{self, LIMIT, Value as V, decode};
use std::sync::Arc;

pub struct Tensor {
    pub dtype: String,
    pub dims: Vec<V>,
    pub data: Arc<[u8]>,
}

/// An extent as a machine number. A larger one is above every limit.
pub fn extent(dim: &V) -> usize {
    match dim {
        V::Int(n) => usize::try_from(n).unwrap_or(usize::MAX),
        _ => usize::MAX,
    }
}

pub fn elements(dims: &[V]) -> usize {
    let dims: Vec<_> = dims.iter().map(extent).collect();
    if dims.contains(&0) {
        return 0;
    }
    dims.into_iter().fold(1, usize::saturating_mul)
}

pub fn int(n: usize) -> V {
    V::Int(n.into())
}

fn frame(tag: u8, body: &[u8]) -> Vec<u8> {
    [&[tag][..], &(body.len() as u64).to_be_bytes(), body].concat()
}

fn width(dtype: &str) -> usize {
    match dtype {
        "bool" | "int8" | "uint8" => 1,
        "int16" | "uint16" | "float16" | "bfloat16" => 2,
        "int32" | "uint32" | "float32" => 4,
        _ => 8,
    }
}

impl Tensor {
    /// The three fields of a decoded tensor. Its frame holds the type, the
    /// shape and the data, so the same decoder reads them as a list.
    pub fn open(value: &V) -> Option<Self> {
        if !matches!(value, V::Tensor(_)) {
            return None;
        }
        let mut encoded = value.encode();
        encoded[0] = b'l';
        let V::List(fields) = decode(&encoded).ok()? else {
            return None;
        };
        match <[V; 3]>::try_from(fields).ok()? {
            [V::Text(dtype), V::List(dims), V::Bytes(data)] => Some(Self { dtype, dims, data }),
            _ => None,
        }
    }

    pub fn size(&self) -> usize {
        self.data.len() / width(&self.dtype)
    }

    fn with(&self, dims: &[V], data: &[u8]) -> V {
        let body = [
            V::Text(self.dtype.clone()).encode(),
            V::List(dims.to_vec()).encode(),
            frame(b'y', data),
        ];
        decode(&frame(b't', &body.concat())).expect("the data of a valid tensor fits its shape")
    }

    /// A tensor of the same type that holds only zeros.
    pub fn zeros(&self, dims: &[V]) -> V {
        self.with(dims, &vec![0; elements(dims) * width(&self.dtype)])
    }

    /// Whole units `from..to` along the first axis.
    pub fn slice(&self, from: usize, to: usize) -> V {
        // A tensor without rows may declare a row of any width.
        let unit = elements(&self.dims[1..]).saturating_mul(width(&self.dtype));
        let mut dims = self.dims.clone();
        dims[0] = int(to - from);
        self.with(&dims, &self.data[from * unit..to * unit])
    }

    /// Every word is a finite number and, where asked, not below zero.
    pub fn sound(&self, nonnegative: bool) -> bool {
        let layout = wire::format(&self.dtype);
        if layout.is_none() && !wire::integer(&self.dtype) {
            return false;
        }
        let signed = !self.dtype.starts_with('u');
        self.data.chunks_exact(width(&self.dtype)).all(|raw| {
            let word = word(raw);
            let sign = signed && word >> (raw.len() * 8 - 1) != 0;
            // A canonical tensor has no negative zero.
            layout.is_none_or(|(e, m)| (word >> m) & ((1 << e) - 1) != (1 << e) - 1)
                && !(nonnegative && sign)
        })
    }

    /// Integer words. Only a negative word has no value here.
    pub fn counts(&self) -> impl Iterator<Item = Option<u64>> + '_ {
        let signed = self.dtype.starts_with('i');
        self.data
            .chunks_exact(width(&self.dtype))
            .map(move |raw| Some(word(raw)).filter(|w| !signed || w >> (raw.len() * 8 - 1) == 0))
    }
}

fn word(raw: &[u8]) -> u64 {
    raw.iter().rev().fold(0, |w, &b| (w << 8) | u64::from(b))
}

pub fn fits(elements: usize) -> bool {
    elements <= LIMIT
}
