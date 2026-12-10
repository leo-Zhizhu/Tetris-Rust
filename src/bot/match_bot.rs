use std::{
    path::Path,
    time::{Duration, Instant},
};

use super::{BotStrategy, MultiPlayerBot, TetrisAction};
use crate::game::{multiplayer::MultiplayerGame, resources::Resources};

/// Maintains both players' games and lets a strategy choose moves for one player.
pub struct MatchBot<S> {
    strategy: S,
    game: MultiplayerGame,
    player: usize,
}

impl<S: BotStrategy> MatchBot<S> {
    /// Start a local match using the seed from the resource configuration.
    pub fn for_player(config: &Path, player: usize) -> Self {
        Self::with_seed(config, player, None)
    }

    /// Start a network match using the seed supplied by the server.
    pub fn for_seeded_player(config: &Path, player: usize, seed: [u8; 16]) -> Self {
        Self::with_seed(config, player, Some(seed))
    }

    // Apply the seed before building the two games and the strategy so they
    // agree on the rules and both players start with the same piece sequence.
    fn with_seed(config: &Path, player: usize, seed: Option<[u8; 16]>) -> Self {
        assert!(player < 2);
        let mut resources = Resources::load(config);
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
    // The default constructor controls player zero.
    fn new(config: &Path) -> Self {
        Self::for_player(config, 0)
    }

    // Pass the controlled player's game first, regardless of its player index.
    fn get_move(&self) -> TetrisAction {
        let games = self.game.games();
        self.strategy
            .choose_move(&games[self.player], Some(&games[1 - self.player]))
    }

    // Replay both applied moves together, including any resulting garbage.
    // Then let the strategy see its own applied move and the updated board.
    fn update_with(&mut self, actions: &[TetrisAction]) {
        assert_eq!(actions.len(), 2);
        self.game.step([actions[0].into(), actions[1].into()]);
        self.strategy
            .observe_move(actions[self.player], &self.game.games()[self.player]);
    }

    // Forward the connection timing to the strategy that uses it.
    fn observe_network(&mut self, received_at: Instant, rtt: Option<Duration>) {
        self.strategy.observe_network(received_at, rtt);
    }
}
