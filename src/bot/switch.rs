use super::{Attack, BotStrategy, TetrisAction, scoring::stack_height};
use crate::game::{Game, resources::Resources};

pub struct Switch {
    attack: Attack,
}

impl BotStrategy for Switch {
    fn new(resources: &Resources) -> Self {
        Self {
            attack: Attack::new(resources),
        }
    }

    fn choose_move(&self, game: &Game, opponent: Option<&Game>) -> TetrisAction {
        if stack_height(game.dead()) <= game.dead().height() / 3 {
            TetrisAction::H
        } else {
            self.attack.choose_move(game, opponent)
        }
    }

    fn observe_move(&mut self, action: TetrisAction, game: &Game) {
        self.attack.observe_move(action, game);
    }
}
