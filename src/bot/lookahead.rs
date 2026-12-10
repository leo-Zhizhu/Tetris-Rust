use super::{
    BotStrategy, TetrisAction,
    placement::{PlacementPlan, placements},
    scoring::attack_score,
};
use crate::game::{
    Game,
    resources::{GameConfig, Resources},
};

pub struct Lookahead {
    config: GameConfig,
    plan: PlacementPlan,
}

impl BotStrategy for Lookahead {
    fn new(resources: &Resources) -> Self {
        Self {
            config: resources.config.clone(),
            plan: PlacementPlan::default(),
        }
    }

    fn choose_move(&self, game: &Game, _: Option<&Game>) -> TetrisAction {
        self.plan.choose(game, &self.config, 4, |mut candidates| {
            let next = game.next_piece();
            candidates.sort_by_cached_key(|p| (attack_score(&p.board, p.lines), p.actions.len()));
            candidates.into_iter().take(6).min_by_key(|p| {
                let current_cost = attack_score(&p.board, p.lines);
                let next_cost = placements(&next, &p.board, &self.config, 4)
                    .iter()
                    .map(|next| attack_score(&next.board, next.lines))
                    .min()
                    .unwrap_or(10_000);
                (current_cost + next_cost, p.actions.len())
            })
        })
    }

    fn observe_move(&mut self, action: TetrisAction, _: &Game) {
        self.plan.observe(action);
    }
}
