use super::{BotStrategy, GreedyDrop, TetrisAction};
use crate::game::{Game, resources::Resources};

pub struct Lag {
    waiting: usize,
    pending: Option<TetrisAction>,
}

impl BotStrategy for Lag {
    fn new(_: &Resources) -> Self {
        Self {
            waiting: 0,
            pending: None,
        }
    }

    fn choose_move(&self, game: &Game, opponent: Option<&Game>) -> TetrisAction {
        if self.waiting > 0 {
            return TetrisAction::E;
        }
        match self.pending {
            Some(action) => action,
            None => GreedyDrop.choose_move(game, opponent),
        }
    }

    fn observe_move(&mut self, _: TetrisAction, game: &Game) {
        if self.waiting > 0 {
            self.waiting -= 1;
        } else {
            self.pending = Some(GreedyDrop.choose_move(game, None));
            self.waiting = 11;
        }
    }
}
