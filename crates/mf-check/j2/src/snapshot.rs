//! Identity of decoded evidence, hashed as canonical frames without building
//! the whole document a second time.
use forge_decision::wire::Value as V;
use sha2::{Digest, Sha256};

fn header(tag: u8, len: usize) -> [u8; 9] {
    let mut bytes = [tag; 9];
    bytes[1..].copy_from_slice(&(len as u64).to_be_bytes());
    bytes
}

/// SHA-256 over the frame of a map from names to already encoded values. With
/// a domain the hashed value is the sequence of that text and the map.
/// Supply the names in code-point order.
pub fn digest(domain: Option<&str>, entries: &[(&str, &[u8])]) -> String {
    assert!(
        entries.windows(2).all(|w| w[0].0 < w[1].0),
        "names of a canonical map increase strictly"
    );
    let body: usize = entries.iter().map(|(k, v)| 9 + k.len() + v.len()).sum();
    let mut hash = Sha256::new();
    if let Some(domain) = domain {
        hash.update(header(b'l', 9 + domain.len() + 9 + body));
        hash.update(header(b's', domain.len()));
        hash.update(domain);
    }
    hash.update(header(b'm', body));
    for (name, value) in entries {
        hash.update(header(b's', name.len()));
        hash.update(name);
        hash.update(value);
    }
    hex::encode(hash.finalize())
}

/// The sequence of distinct values, sorted by their frames.
pub fn copies(values: impl IntoIterator<Item = V>) -> V {
    let mut all: Vec<_> = values.into_iter().collect();
    all.sort_by_cached_key(V::encode);
    all.dedup();
    V::List(all)
}
