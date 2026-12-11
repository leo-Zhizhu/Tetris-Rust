use std::time::Duration;

use rand::{Rng, SeedableRng};
use rand_xoshiro::Xoshiro128PlusPlus;

use crate::bot::BotKind;

pub(super) fn mix(count: usize) -> Vec<usize> {
    let weights = [22, 20, 14, 10, 10, 10, 8, 3, 1, 1, 1];
    let minimum = count.min(weights.len());
    let extras = count - minimum;
    let mut counts = weights.map(|weight| extras * weight / 100);
    let assigned: usize = counts.iter().sum();
    let mut remainders = (0..weights.len()).collect::<Vec<_>>();
    remainders.sort_by_key(|&i| std::cmp::Reverse(extras * weights[i] % 100));
    for &i in remainders.iter().take(extras - assigned) {
        counts[i] += 1;
    }
    for count in counts.iter_mut().take(minimum) {
        *count += 1;
    }
    let mut groups = Vec::with_capacity(count);
    for (group, size) in counts.into_iter().enumerate() {
        for _ in 0..size {
            groups.push(group);
        }
    }
    groups
}

pub(super) struct Schedule {
    rng: Xoshiro128PlusPlus,
    group: usize,
}

impl Schedule {
    pub fn new(seed: u64, id: usize, group: usize) -> Self {
        let seed = seed ^ (id as u64).wrapping_mul(0x9e3779b97f4a7c15);
        Self {
            rng: Xoshiro128PlusPlus::seed_from_u64(seed),
            group,
        }
    }

    fn draw(&mut self) -> f64 {
        (f64::from(self.rng.next_u32()) + 0.5) / 4_294_967_296.0
    }

    pub fn ramp(&mut self, span: Duration) -> Duration {
        span.mul_f64(self.draw())
    }

    pub fn rest(&mut self, mean: Duration, period: Duration, elapsed: Duration) -> Duration {
        if mean.is_zero() {
            return Duration::ZERO;
        }
        let phase = std::f64::consts::TAU * elapsed.as_secs_f64() / period.as_secs_f64();
        let offset = std::f64::consts::TAU * self.group as f64 / BotKind::ALL.len() as f64;
        let factor = 1.0 - 0.20 * phase.sin() - 0.25 * (phase + offset).sin();
        let draw = -self.draw().ln();
        Duration::from_secs_f64(
            (mean.as_secs_f64() * factor * draw).clamp(0.02, 4.0 * mean.as_secs_f64().max(0.02)),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::mix;

    #[test]
    fn two_and_twelve_client_strategy_mixes() {
        assert_eq!(mix(2), [0, 1]);
        assert_eq!(mix(12), [0, 0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10]);
    }
}
