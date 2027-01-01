use super::*;
use std::ops::{Deref, DerefMut};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Use {
    // From a parameter the first value is the absolute row. From a
    // result it is the forward distance to the consuming row.
    Input(usize, usize),
    Exit(usize),
}
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Readers {
    pub schema: Data,
    pub consumers: Vec<Use>,
}
#[derive(Default)]
pub struct Uses(BTreeSet<Arc<Readers>>);
#[derive(Debug, Clone, Default)]
pub struct Inverse(BTreeMap<Link, Arc<Readers>>);
impl Deref for Inverse {
    type Target = BTreeMap<Link, Arc<Readers>>;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}
impl DerefMut for Inverse {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}
impl Uses {
    pub fn rebuild(&mut self, r: &Region) -> Result<Inverse> {
        let mut index = BTreeMap::new();
        let mut add = |link, schema: &Data| {
            index.insert(
                link,
                Readers {
                    schema: schema.clone(),
                    consumers: vec![],
                },
            );
        };
        for (p, b) in r.parameters.iter().enumerate() {
            add(Link::Parameter(p), b);
        }
        for (i, row) in r.rows.iter().enumerate() {
            for (j, b) in row.results.iter().enumerate() {
                add(Link::Result(i, j), b);
            }
        }
        for (i, row) in r.rows.iter().enumerate() {
            for (j, &link) in row.inputs.iter().enumerate() {
                r.port(link, i)?;
                let at = match link {
                    Link::Parameter(_) => i,
                    Link::Result(source, _) => i - source,
                };
                index
                    .get_mut(&link)
                    .ok_or(LINK)?
                    .consumers
                    .push(Use::Input(at, j));
            }
        }
        for (i, link) in r.exits.iter().enumerate() {
            index
                .get_mut(link)
                .ok_or(LINK)?
                .consumers
                .push(Use::Exit(i));
        }
        self.0.retain(|v| Arc::strong_count(v) > 1);
        let mut result = Inverse::default();
        for (source, readers) in index {
            let interned = self.0.get(&readers).cloned().unwrap_or_else(|| {
                let entry = Arc::new(readers);
                self.0.insert(entry.clone());
                entry
            });
            result.insert(source, interned);
        }
        if !result.validate(r) {
            return Err(LINK);
        }
        Ok(result)
    }
}
impl Inverse {
    pub fn validate(&self, r: &Region) -> bool {
        let count = r.parameters.len() + r.rows.iter().map(|row| row.results.len()).sum::<usize>();
        if count != self.len() {
            return false;
        }
        let expected = r.exits.len() + r.rows.iter().map(|row| row.inputs.len()).sum::<usize>();
        let mut n = 0;
        for (&source, readers) in self.iter() {
            if r.port(source, r.rows.len()) != Ok(readers.schema.as_slice())
                || !readers.consumers.windows(2).all(|p| p[0] < p[1])
            {
                return false;
            }
            for use_ in &readers.consumers {
                let link = match *use_ {
                    Use::Input(delta, j) => {
                        let at = match source {
                            Link::Parameter(_) => Some(delta),
                            Link::Result(i, _) if delta > 0 => i.checked_add(delta),
                            _ => None,
                        };
                        at.and_then(|i| r.rows.get(i))
                            .and_then(|row| row.inputs.get(j))
                    }
                    Use::Exit(i) => r.exits.get(i),
                };
                if link != Some(&source) {
                    return false;
                }
                n += 1;
            }
        }
        n == expected
    }
}
