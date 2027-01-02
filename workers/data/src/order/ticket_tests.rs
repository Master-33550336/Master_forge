// This test alone builds short cycles. The reader must handle much larger
// weights without allocating or stepping through the cycle.
use super::tickets::Tickets;

#[test]
fn every_short_prefix_matches_an_explicit_sort() {
    let numbers = [7, 2, 4];
    for a in 0u64..=6 {
        for b in 0u64..=6 {
            for c in 0u64..=6 {
                let weights = [a, b, c];
                if weights == [0; 3] {
                    continue;
                }
                let mut cycle = Vec::new();
                for (index, &weight) in weights.iter().enumerate() {
                    for j in 0..weight {
                        cycle.push((2 * j + 1, weight, index));
                    }
                }
                cycle.sort_unstable_by(|&(x, w, i), &(y, v, k)| {
                    (x * v, numbers[i]).cmp(&(y * w, numbers[k]))
                });
                let tickets = Tickets::new(&numbers, &weights).unwrap();
                let mut counts = [0; 3];
                for (i, &(_, _, owner)) in
                    cycle.iter().cycle().take(2 * cycle.len() + 1).enumerate()
                {
                    let (index, before) = tickets.at(i as u64).unwrap();
                    assert_eq!(
                        (index, before.as_slice()),
                        (owner, counts.as_slice()),
                        "weights {weights:?} at {i}"
                    );
                    counts[owner] += 1;
                }
            }
        }
    }
}

#[test]
fn a_single_rare_ticket_wins_the_middle_tie_by_component_number() {
    let max = (1u64 << 62) - 1;
    let half = max / 2;
    let weights = [max, 1];
    let tickets = Tickets::new(&[7, 2], &weights).unwrap();
    assert_eq!(tickets.at(half - 1).unwrap(), (0, vec![half - 1, 0]));
    assert_eq!(tickets.at(half).unwrap(), (1, vec![half, 0]));
    assert_eq!(tickets.at(half + 1).unwrap(), (0, vec![half, 1]));
    assert_eq!(tickets.at(u64::MAX).unwrap(), (0, vec![4 * max - 1, 4]));
}

#[test]
fn nearby_tickets_remain_distinct_and_counts_fit_the_position() {
    let max = (1u64 << 62) - 1;
    let weights = [max, max - 1];
    let tickets = Tickets::new(&[1, 0], &weights).unwrap();
    assert_eq!(tickets.at(0).unwrap(), (0, vec![0, 0]));
    assert_eq!(
        tickets.at(2 * max - 2).unwrap(),
        (0, vec![max - 1, max - 1])
    );
    let weights = [max, max, max, max, max - 1];
    let wide = Tickets::new(&[3, 2, 1, 0, 4], &weights).unwrap();
    assert_eq!(wide.at(0).unwrap(), (3, vec![0; 5]));
    let (_, counts) = wide.at(u64::MAX).unwrap();
    assert_eq!(
        counts.into_iter().map(u128::from).sum::<u128>(),
        u128::from(u64::MAX)
    );
}
