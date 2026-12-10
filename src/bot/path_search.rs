use std::{cell::RefCell, collections::VecDeque, path::Path, sync::Arc};

use super::{
    BotStrategy, SinglePlayerBot, TetrisAction,
    greedy_drop::GreedyDrop,
    search::{SearchContext, SearchLimits},
    simulation::SimulationControl,
};
use crate::game::{Game, resources::Resources};

/// The single-player bot used by the assignment tests.
pub struct PathSearchBot {
    game: Game,
    strategy: PathSearch,
}

impl PathSearchBot {
    /// Borrow the bot's game so callers can inspect its board and progress.
    pub fn game(&self) -> &Game {
        &self.game
    }
}

impl SinglePlayerBot for PathSearchBot {
    // Give the game and its search workers the same rules and piece definitions.
    fn new(config: &Path) -> Self {
        let resources = Resources::load(config);
        Self {
            strategy: PathSearch::new(&resources),
            game: Game::new(resources),
        }
    }

    // Ask the strategy for the next action. The game advances in update_with.
    fn get_move(&self) -> TetrisAction {
        self.strategy.choose_move(&self.game, None)
    }

    // Replay the move that was actually applied, then reconcile the saved plan.
    fn update_with(&mut self, action: TetrisAction) {
        self.game.step(action.into());
        self.strategy.observe_move(action, &self.game);
    }
}

/// Plans a sequence of frame-by-frame moves for one falling piece.
pub struct PathSearch {
    simulation: SimulationControl,
    // The public get_move takes &self. The cache can be filled through that
    // shared reference while the game itself stays unchanged.
    actions: RefCell<VecDeque<TetrisAction>>,
}

impl BotStrategy for PathSearch {
    // Start the worker pool once and reuse it for successive pieces.
    fn new(resources: &Resources) -> Self {
        Self {
            simulation: SimulationControl::new(Arc::new(resources.clone())),
            actions: RefCell::new(VecDeque::new()),
        }
    }

    // The regular path search uses the default depth and has no time deadline.
    fn choose_move(&self, game: &Game, _: Option<&Game>) -> TetrisAction {
        self.choose_move_with_limits(game, SearchLimits::default())
    }

    // When the planned move was applied, keep the remaining path. A different
    // move can leave the piece in a different state, so discard that path.
    fn observe_move(&mut self, action: TetrisAction, game: &Game) {
        let actions = self.actions.get_mut();
        if actions.pop_front() != Some(action) || game.is_over() {
            actions.clear();
        }
    }
}

impl PathSearch {
    /// Return the next cached move or plan a new path within the given limits.
    ///
    /// Each plan ends with the current piece locking. The caller confirms each
    /// applied move through observe_move before asking for another.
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
            // With no time or depth left for a new plan, use the cheaper strategy.
            if limits.max_depth == 0 || limits.expired() {
                return GreedyDrop.choose_move(game, None);
            }
            // Give every worker the same snapshot of the board and falling piece.
            let context = Arc::new(SearchContext {
                board: game.dead().clone(),
                piece: piece.clone(),
            });
            // If the workers found no usable landing, fall back to a hard drop.
            *actions = match self.simulation.search_with_limits(context, limits) {
                Some(result) => result.actions.into(),
                None => VecDeque::from([TetrisAction::H]),
            };
        }
        // Leave the first action queued until observe_move confirms what happened.
        actions[0]
    }
}
