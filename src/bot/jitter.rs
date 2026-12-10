use super::{BotStrategy, Rotate, TetrisAction};
use crate::game::{Game, resources::Resources};

const GAPS: [usize; 8] = [0, 0, 1, 0, 12, 0, 2, 22];

pub struct Jitter {
    rotate: Rotate,
    gap_index: usize,
    waiting: usize,
}

impl BotStrategy for Jitter {
    fn new(resources: &Resources) -> Self {
        Self {
            rotate: Rotate::new(resources),
            gap_index: 0,
            waiting: 0,
        }
    }

    fn choose_move(&self, game: &Game, opponent: Option<&Game>) -> TetrisAction {
        if self.waiting > 0 {
            TetrisAction::E
        } else {
            self.rotate.choose_move(game, opponent)
        }
    }

    fn observe_move(&mut self, action: TetrisAction, game: &Game) {
        self.rotate.observe_move(action, game);
        if self.waiting > 0 {
            self.waiting -= 1;
        } else {
            self.waiting = GAPS[self.gap_index];
            self.gap_index = (self.gap_index + 1) % GAPS.len();
        }
    }
}
