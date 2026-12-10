use super::{BotStrategy, TetrisAction, placement::PlacementPlan, scoring::board_score};
use crate::game::{
    Game,
    resources::{GameConfig, Resources},
};

pub struct Rotate {
    config: GameConfig,
    plan: PlacementPlan,
}

impl BotStrategy for Rotate {
    fn new(resources: &Resources) -> Self {
        Self {
            config: resources.config.clone(),
            plan: PlacementPlan::default(),
        }
    }

    fn choose_move(&self, game: &Game, _: Option<&Game>) -> TetrisAction {
        self.plan.choose(game, &self.config, 2, |candidates| {
            candidates
                .into_iter()
                .min_by_key(|p| (board_score(&p.board, p.lines), p.actions.len()))
        })
    }

    fn observe_move(&mut self, action: TetrisAction, _: &Game) {
        self.plan.observe(action);
    }
}
