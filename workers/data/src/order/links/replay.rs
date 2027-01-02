//! Deterministic positions only. This is not a shard access handle.
use super::{Tickets, VerifiedOrder};
use crate::order::{Error, Permutation, Reset, Result, Stage, require};
use mf_types::{ObjectId, ObjectType, records::ComponentPopulation};
use sha2::{Digest, Sha256};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Draw {
    pub update: u64,
    pub position: u64,
    pub rank: u64,
    pub component: u64,
    pub pass: u64,
    pub slot: u64,
    pub table_position: u64,
    pub item: u64,
}

type Key = ([u8; 32], u64);
struct Pool<'a> {
    table: &'a [u64],
    consumed: u64,
    keys: Vec<Key>,
    pass: Option<u64>,
    #[cfg(test)]
    collision: bool,
}

fn sort_positions(keys: &mut Vec<Key>, n: u64, digest: impl Fn(u64) -> [u8; 32]) {
    keys.clear();
    keys.extend((0..n).map(|j| (digest(j), j)));
    keys.sort_unstable();
}

impl Pool<'_> {
    fn draw(&mut self, seed: Option<u64>, component: u64) -> Result<(u64, u64, u64, u64)> {
        let n = self.table.len() as u64;
        require(n != 0, "the ticket's nonempty component")?;
        let (pass, slot) = (self.consumed / n, self.consumed % n);
        let position = if let Some(seed) = seed {
            if self.pass != Some(pass) {
                let mut base = Sha256::new();
                base.update(b"mf/order/1\0");
                for word in [seed, component, pass] {
                    base.update(word.to_le_bytes());
                }
                sort_positions(&mut self.keys, n, |j| {
                    #[cfg(test)]
                    if self.collision {
                        return [0; 32];
                    }
                    base.clone().chain_update(j.to_le_bytes()).finalize().into()
                });
                self.pass = Some(pass);
            }
            self.keys[slot as usize].1
        } else {
            slot
        };
        self.consumed = self.consumed.checked_add(1).ok_or(Error::Limit)?;
        Ok((pass, slot, position, self.table[position as usize]))
    }
}

pub struct Replay<'a> {
    pools: Vec<Pool<'a>>,
    numbers: &'a [u64],
    stages: &'a [Stage],
    tickets: Option<Tickets<'a>>,
    seed: Option<u64>,
    world: u64,
    update: u64,
    position: u64,
    within: u64,
}

impl VerifiedOrder<'_> {
    /// Bind the supplied populations in allocation order. The byte and depth
    /// limits apply per encoded object. The sort quota covers all resident
    /// packed keys across components, separately from per-pass bounds.
    pub fn replay<'a>(
        &'a self,
        inputs: &'a [ComponentPopulation],
        limit: usize,
        depth: usize,
        mut sort_bytes: u64,
    ) -> Result<Replay<'a>> {
        require(
            inputs.len() == self.prefix.assigned.len(),
            "one population per assigned component",
        )?;
        let seed = (self.program.permutation == Permutation::Shuffled).then_some(self.cursor.seed);
        require(
            seed.is_none() || self.program.reset == Reset::PerUnit,
            "sequential order for units sharing carried state",
        )?;
        let segment = self
            .segments
            .last()
            .ok_or(Error::Invalid("the current segment"))?;
        let stages = &segment.stages[segment.stages.partition_point(|s| s.end <= self.cursor.k)..];
        let mut pools = Vec::new();
        pools
            .try_reserve_exact(inputs.len())
            .map_err(|_| Error::Limit)?;
        for (input, &(component, consumed)) in inputs.iter().zip(&self.prefix.assigned) {
            require(
                input.index_table.len() as u64 == component.units,
                "the eligible table length",
            )?;
            require(
                input.population.iter().all(|entry| {
                    self.program
                        .manifests
                        .binary_search(&ObjectId::from_bytes(entry.manifest))
                        .is_ok()
                }),
                "population manifests",
            )?;
            let bytes = input
                .encode(limit, depth)
                .map_err(|_| Error::Invalid("the population, indices and encoding limits"))?;
            require(
                component.identity == bytes.identity()
                    && component.index_table == ObjectType::BLOB.id_of(&bytes.index_table),
                "population and table IDs",
            )?;
            pools.push(Pool {
                table: &input.index_table,
                consumed,
                pass: None,
                #[cfg(test)]
                collision: false,
                keys: Vec::new(),
            });
        }
        if seed.is_some() {
            for (local, &number) in self.prefix.local.iter().enumerate() {
                if !stages.iter().any(|s| s.weights[local] != 0) {
                    continue;
                }
                let pool = &mut pools[number as usize];
                let bytes = (pool.table.len() as u64)
                    .checked_mul(size_of::<Key>() as u64)
                    .ok_or(Error::Limit)?;
                require(
                    bytes <= self.program.bounds.max_sort_bytes,
                    "per-pass sort storage",
                )?;
                sort_bytes = sort_bytes.checked_sub(bytes).ok_or(Error::Limit)?;
                pool.keys
                    .try_reserve_exact(pool.table.len())
                    .map_err(|_| Error::Limit)?;
            }
        }
        Ok(Replay {
            pools,
            numbers: &self.prefix.local,
            stages,
            tickets: None,
            seed,
            world: self.cursor.world,
            update: self.cursor.k,
            position: self.cursor.i,
            within: 0,
        })
    }
}

impl Replay<'_> {
    #[cfg(test)]
    pub(crate) fn collide(&mut self) {
        for pool in &mut self.pools {
            pool.collision = true;
        }
    }

    pub(crate) fn batch_size(&self) -> Option<u64> {
        self.stages.first().map(|s| s.batch)
    }

    /// Number still to issue to one rank in the current update. A rank can
    /// receive zero items, including when the world is larger than the batch.
    pub fn remaining_for_rank(&self, rank: u64) -> Result<u64> {
        require(rank < self.world, "rank within the current world")?;
        let Some(stage) = self.stages.first() else {
            return Ok(0);
        };
        let remaining = stage.batch - self.within;
        let next = self.position % self.world;
        let distance = if rank >= next {
            rank - next
        } else {
            self.world - (next - rank)
        };
        Ok(remaining / self.world + u64::from(distance < remaining % self.world))
    }

    /// Issue one planned position. Issuing it does not advance a committed cursor.
    pub fn draw(&mut self) -> Result<Option<Draw>> {
        let Some(stage) = self.stages.first() else {
            return Ok(None);
        };
        if self.tickets.is_none() {
            self.tickets = Some(Tickets::new(self.numbers, &stage.weights)?);
        }
        // The whole stage and cumulative position were checked at admission.
        let offset = (self.update - stage.start) * stage.batch + self.within;
        let owner = self
            .tickets
            .as_ref()
            .ok_or(Error::Invalid("stage tickets"))?
            .owner(offset)?;
        let (pass, slot, table_position, item) = self.pools[owner].draw(self.seed, owner as u64)?;
        let draw = Draw {
            update: self.update,
            position: self.position,
            rank: self.position % self.world,
            component: owner as u64,
            pass,
            slot,
            table_position,
            item,
        };
        self.position += 1;
        self.within += 1;
        if self.within == stage.batch {
            self.within = 0;
            self.update += 1;
            if self.update == stage.end {
                self.stages = &self.stages[1..];
                self.tickets = None;
            }
        }
        Ok(Some(draw))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn equal_keys_resolve_by_table_position() {
        let mut keys = Vec::new();
        sort_positions(&mut keys, 100, |j| [(j % 3) as u8; 32]);
        for pair in keys.windows(2) {
            assert!(pair[0] < pair[1]);
        }
        assert_eq!(keys.len(), 100);
    }
}
