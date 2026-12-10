use std::{
    path::Path,
    time::{Duration, Instant},
};

use super::{BotStrategy, MultiPlayerBot, TetrisAction};
use crate::game::{multiplayer::MultiplayerGame, resources::Resources};

pub struct MatchBot<S> {
    strategy: S,
    game: MultiplayerGame,
    player: usize,
}

impl<S: BotStrategy> MatchBot<S> {
    pub fn for_player(config: &Path, player: usize) -> Self {
        Self::with_seed(config, player, None)
    }

    pub fn for_seeded_player(config: &Path, player: usize, seed: [u8; 16]) -> Self {
        Self::with_seed(config, player, Some(seed))
    }

    fn with_seed(config: &Path, player: usize, seed: Option<[u8; 16]>) -> Self {
        Self::from_resources(Resources::load(config), player, seed)
    }

    pub(super) fn from_resources(
        mut resources: Resources,
        player: usize,
        seed: Option<[u8; 16]>,
    ) -> Self {
        if let Some(seed) = seed {
            resources.config.random_seed = seed;
        }
        Self {
            strategy: S::new(&resources),
            game: MultiplayerGame::new([resources.clone(), resources]),
            player,
        }
    }
}

impl<S: BotStrategy> MultiPlayerBot for MatchBot<S> {
    fn new(config: &Path) -> Self {
        Self::for_player(config, 0)
    }

    fn get_move(&self) -> TetrisAction {
        let games = self.game.games();
        self.strategy
            .choose_move(&games[self.player], Some(&games[1 - self.player]))
    }

    fn update_with(&mut self, actions: &[TetrisAction]) {
        self.game.step([actions[0].into(), actions[1].into()]);
        self.strategy
            .observe_move(actions[self.player], &self.game.games()[self.player]);
    }

    fn observe_network(&mut self, received_at: Instant, rtt: Option<Duration>) {
        self.strategy.observe_network(received_at, rtt);
    }
}
