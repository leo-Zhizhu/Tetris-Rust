use std::time::{Duration, Instant};

use super::{BotStrategy, TetrisAction, path_search::PathSearch, search::SearchLimits};
use crate::{
    game::{Game, resources::Resources},
    network::TICK_INTERVAL,
};

// Starting values for local use. Tune these with placement timings and RTTs on the cloud.
const INITIAL_RTT: Duration = Duration::from_millis(4);
const SEND_MARGIN: Duration = Duration::from_millis(1);
const TIME_PER_EXTRA_STEP: Duration = Duration::from_millis(1);

/// Uses the regular path search with a time budget based on recent TCP latency.
pub struct JustInTimeSearch {
    search: PathSearch,
    rtt: Option<Duration>,
    frame_received: Instant,
}

impl JustInTimeSearch {
    // Reserve the estimated round-trip time and a small send margin from one
    // server tick. The rest of that tick is the planning budget.
    fn search_limits(&self) -> SearchLimits {
        let reserved = self.rtt.unwrap_or(INITIAL_RTT) + SEND_MARGIN;
        let mut budget = Duration::ZERO;
        if reserved < TICK_INTERVAL {
            budget = TICK_INTERVAL - reserved;
        }
        // Start the clock at frame arrival so replaying the frame and other
        // work already done by the client count against the budget.
        let deadline = self.frame_received + budget;
        let now = Instant::now();
        let mut max_depth = 0;
        if now < deadline {
            // One action can cover an immediate drop. Allow one additional
            // simulated action for each full interval of time still available.
            let remaining = deadline - now;
            max_depth = 1 + (remaining.as_micros() / TIME_PER_EXTRA_STEP.as_micros()) as usize;
        }
        SearchLimits {
            max_depth,
            deadline: Some(deadline),
        }
    }
}

impl BotStrategy for JustInTimeSearch {
    // Reuse PathSearch's pool and cache. Until the first sample arrives, the
    // budget uses INITIAL_RTT.
    fn new(resources: &Resources) -> Self {
        Self {
            search: PathSearch::new(resources),
            rtt: None,
            frame_received: Instant::now(),
        }
    }

    // A saved path can supply the next move immediately. The limits apply when
    // PathSearch needs to plan a new path.
    fn choose_move(&self, game: &Game, _: Option<&Game>) -> TetrisAction {
        self.search
            .choose_move_with_limits(game, self.search_limits())
    }

    // The shared search owns the plan and knows when the applied move invalidates it.
    fn observe_move(&mut self, action: TetrisAction, game: &Game) {
        self.search.observe_move(action, game);
    }

    // Record every arrival time. When TCP supplies a sample, blend in 25% of
    // it and keep 75% of the previous estimate to smooth short-lived changes.
    fn observe_network(&mut self, received_at: Instant, rtt: Option<Duration>) {
        self.frame_received = received_at;
        if let Some(sample) = rtt {
            self.rtt = Some(match self.rtt {
                Some(previous) => (previous * 3 + sample) / 4,
                None => sample,
            });
        }
    }
}
