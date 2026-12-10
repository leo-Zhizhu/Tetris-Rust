use std::{
    path::Path,
    time::{Duration, Instant},
};

use crate::game::{Game, action::Action, multiplayer::MultiplayerGame, resources::Resources};

mod attack;
mod greedy_drop;
mod hard_drop;
mod jitter;
mod just_in_time;
mod lag;
mod lookahead;
mod match_bot;
mod path_search;
mod placement;
mod registry;
mod rotate;
mod scoring;
pub mod search;
pub mod simulation;
mod switch;
mod versus_search;

pub use attack::Attack;
pub use greedy_drop::GreedyDrop;
pub use hard_drop::HardDrop;
pub use jitter::Jitter;
pub use just_in_time::JustInTimeSearch;
pub use lag::Lag;
pub use lookahead::Lookahead;
pub use match_bot::MatchBot;
pub use path_search::{PathSearch, PathSearchBot};
pub use registry::BotKind;
pub use rotate::Rotate;
pub use scoring::board_score;
pub use switch::Switch;
pub use versus_search::VersusSearch;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum TetrisAction {
    C = b'C',
    W = b'W',
    L = b'L',
    R = b'R',
    D = b'D',
    H = b'H',
    E = b'E',
}

impl TetrisAction {
    pub(crate) const ALL: [Self; 7] = [
        Self::H,
        Self::W,
        Self::C,
        Self::L,
        Self::R,
        Self::D,
        Self::E,
    ];
}

impl From<TetrisAction> for Action {
    fn from(action: TetrisAction) -> Self {
        match action {
            TetrisAction::C => Action::RotateClockwise,
            TetrisAction::W => Action::RotateCounterclockwise,
            TetrisAction::L => Action::Left,
            TetrisAction::R => Action::Right,
            TetrisAction::D => Action::SoftDrop,
            TetrisAction::H => Action::HardDrop,
            TetrisAction::E => Action::Wait,
        }
    }
}

pub trait SinglePlayerBot {
    fn new(config: &Path) -> Self;

    fn get_move(&self) -> TetrisAction;

    fn update_with(&mut self, action: TetrisAction);
}

pub trait MultiPlayerBot {
    fn new(config: &Path) -> Self
    where
        Self: Sized;

    fn get_move(&self) -> TetrisAction;

    fn update_with(&mut self, p_actions: &[TetrisAction]);

    fn observe_network(&mut self, _received_at: Instant, _rtt: Option<Duration>) {}
}

pub trait BotStrategy {
    fn new(resources: &Resources) -> Self;

    fn choose_move(&self, game: &Game, opponent: Option<&Game>) -> TetrisAction;

    fn observe_move(&mut self, _action: TetrisAction, _game: &Game) {}

    fn observe_match(&mut self, action: TetrisAction, game: &MultiplayerGame, player: usize) {
        self.observe_move(action, &game.games()[player]);
    }

    fn observe_network(&mut self, _received_at: Instant, _rtt: Option<Duration>) {}
}

pub type HardDropBot = MatchBot<HardDrop>;
pub type GreedyDropBot = MatchBot<GreedyDrop>;
pub type JustInTimeBot = MatchBot<JustInTimeSearch>;
pub type VersusSearchBot = MatchBot<VersusSearch>;
