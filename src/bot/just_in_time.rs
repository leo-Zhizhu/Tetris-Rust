use std::time::{Duration, Instant};

use super::{BotStrategy, TetrisAction, path_search::PathSearch, search::SearchLimits};
use crate::{
    game::{Game, resources::Resources},
    network::TICK_INTERVAL,
};

const INITIAL_RTT: Duration = Duration::from_millis(4);
const SEND_MARGIN: Duration = Duration::from_millis(2);
const TIME_PER_EXTRA_STEP: Duration = Duration::from_micros(1500);

pub struct JustInTimeSearch {
    search: PathSearch,
    rtt: Option<Duration>,
    frame_received: Instant,
}

impl JustInTimeSearch {
    fn search_limits(&self) -> SearchLimits {
        let reserved = self.rtt.unwrap_or(INITIAL_RTT) + SEND_MARGIN;
        let mut budget = Duration::ZERO;
        if reserved < TICK_INTERVAL {
            budget = TICK_INTERVAL - reserved;
        }
        let deadline = self.frame_received + budget;
        let now = Instant::now();
        let mut max_depth = 0;
        if now < deadline {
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
    fn new(resources: &Resources) -> Self {
        Self {
            search: PathSearch::new(resources),
            rtt: None,
            frame_received: Instant::now(),
        }
    }

    fn choose_move(&self, game: &Game, _: Option<&Game>) -> TetrisAction {
        self.search
            .choose_move_with_limits(game, self.search_limits())
    }

    fn observe_move(&mut self, action: TetrisAction, game: &Game) {
        self.search.observe_move(action, game);
    }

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
