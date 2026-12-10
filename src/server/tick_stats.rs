use std::{fmt::Write, time::Instant};

use crate::network::TICK_INTERVAL;

#[derive(Default)]
pub(super) struct TickStats {
    first: Option<Instant>,
    elapsed_ns: Vec<u64>,
}

impl TickStats {
    pub fn record(&mut self, now: Instant) {
        let first = *self.first.get_or_insert(now);
        self.elapsed_ns
            .push(now.duration_since(first).as_nanos() as u64);
    }

    pub fn text(&self) -> String {
        let mut text = String::new();
        for (index, pair) in self.elapsed_ns.windows(2).enumerate() {
            let tick = index + 1;
            let interval = (pair[1] - pair[0]) / 1_000;
            let scheduled = tick as i128 * TICK_INTERVAL.as_nanos() as i128;
            let lateness = (i128::from(pair[1]) - scheduled) / 1_000;
            writeln!(text, "{tick} {interval} {lateness}").unwrap();
        }
        text
    }
}
