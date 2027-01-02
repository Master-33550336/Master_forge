//! Random access to a merged cycle without constructing it.
use super::{Error, Result, require};

pub(super) struct Tickets<'a> {
    numbers: &'a [u64],
    weights: Vec<u64>,
    total: u128,
}

fn gcd(mut a: u64, mut b: u64) -> u64 {
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a
}

impl<'a> Tickets<'a> {
    pub(super) fn new(numbers: &'a [u64], weights: &[u64]) -> Result<Self> {
        require(
            numbers.len() == weights.len() && weights.iter().all(|&w| w < 1 << 62),
            "ticket weights",
        )?;
        let divisor = weights.iter().copied().fold(0, gcd);
        require(divisor != 0, "nonzero ticket weights")?;
        let weights: Vec<_> = weights.iter().map(|w| w / divisor).collect();
        let total = weights.iter().copied().map(u128::from).sum();
        Ok(Self {
            numbers,
            weights,
            total,
        })
    }

    // Count odd numerators (2t+1) from component k below ticket j of i.
    // Include equality only for the smaller global component number.
    fn before(&self, i: usize, j: u64, k: usize) -> u128 {
        let w = self.weights[k];
        if w == 0 {
            return 0;
        }
        let product = u128::from(2 * j + 1) * u128::from(w);
        let strict = self.numbers[k] >= self.numbers[i];
        let bound = (product - u128::from(strict)) / u128::from(self.weights[i]);
        bound.div_ceil(2)
    }

    fn find(&self, rank: u64) -> Result<(usize, u64)> {
        let target = u128::from(rank) % self.total;
        for (i, &weight) in self.weights.iter().enumerate() {
            let (mut low, mut high) = (0, weight);
            while low < high {
                let mid = low + (high - low) / 2;
                let position: u128 = (0..self.weights.len())
                    .map(|k| self.before(i, mid, k))
                    .sum();
                match position.cmp(&target) {
                    std::cmp::Ordering::Less => low = mid + 1,
                    std::cmp::Ordering::Greater => high = mid,
                    std::cmp::Ordering::Equal => return Ok((i, mid)),
                }
            }
        }
        Err(Error::Invalid("ticket rank"))
    }

    pub(super) fn owner(&self, rank: u64) -> Result<usize> {
        let (local, _) = self.find(rank)?;
        Ok(self.numbers[local] as usize)
    }

    /// Return the local owner and each local component's count before rank.
    pub(super) fn at(&self, rank: u64) -> Result<(usize, Vec<u64>)> {
        let (i, mid) = self.find(rank)?;
        let cycles = u128::from(rank) / self.total;
        let counts = self
            .weights
            .iter()
            .enumerate()
            .map(|(k, &w)| {
                u64::try_from(cycles * u128::from(w) + self.before(i, mid, k))
                    .map_err(|_| Error::Limit)
            })
            .collect::<Result<_>>()?;
        Ok((i, counts))
    }
}
