use std::{cell::RefCell, collections::VecDeque, path::Path, sync::Arc};

use super::{
    BotStrategy, SinglePlayerBot, TetrisAction,
    greedy_drop::GreedyDrop,
    search::{SearchContext, SearchLimits},
    simulation::SimulationControl,
};
use crate::game::{Game, resources::Resources};

pub struct PathSearchBot {
    game: Game,
    strategy: PathSearch,
}

impl PathSearchBot {
    pub fn game(&self) -> &Game {
        &self.game
    }
}

impl SinglePlayerBot for PathSearchBot {
    fn new(config: &Path) -> Self {
        let resources = Resources::load(config);
        Self {
            strategy: PathSearch::new(&resources),
            game: Game::new(resources),
        }
    }

    fn get_move(&self) -> TetrisAction {
        self.strategy.choose_move(&self.game, None)
    }

    fn update_with(&mut self, action: TetrisAction) {
        self.game.step(action.into());
        self.strategy.observe_move(action, &self.game);
    }
}

pub struct PathSearch {
    simulation: SimulationControl,
    actions: RefCell<VecDeque<TetrisAction>>,
}

impl BotStrategy for PathSearch {
    fn new(resources: &Resources) -> Self {
        Self {
            simulation: SimulationControl::new(Arc::new(resources.clone())),
            actions: RefCell::new(VecDeque::new()),
        }
    }

    fn choose_move(&self, game: &Game, _: Option<&Game>) -> TetrisAction {
        self.choose_move_with_limits(game, SearchLimits::default())
    }

    fn observe_move(&mut self, action: TetrisAction, game: &Game) {
        let actions = self.actions.get_mut();
        if actions.pop_front() != Some(action) || game.is_over() {
            actions.clear();
        }
    }
}

impl PathSearch {
    pub(super) fn choose_move_with_limits(
        &self,
        game: &Game,
        limits: SearchLimits,
    ) -> TetrisAction {
        let Some(piece) = game.active() else {
            return TetrisAction::E;
        };

        let mut actions = self.actions.borrow_mut();
        if actions.is_empty() {
            if limits.max_depth == 0 || limits.expired() {
                return GreedyDrop.choose_move(game, None);
            }
            let context = Arc::new(SearchContext {
                board: game.dead().clone(),
                piece: piece.clone(),
            });
            *actions = match self.simulation.search_with_limits(context, limits) {
                Some(result) => result.actions.into(),
                None => VecDeque::from([TetrisAction::H]),
            };
        }
        actions[0]
    }
}
