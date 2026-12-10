use super::{BotStrategy, TetrisAction};
use crate::game::{Game, resources::Resources};

/// A baseline strategy that always hard-drops the current piece.
pub struct HardDrop;

impl BotStrategy for HardDrop {
    // Every move is the same, so the strategy has no settings or state to save.
    fn new(_: &Resources) -> Self {
        Self
    }

    // The game engine handles the actual drop and locks the piece in place.
    fn choose_move(&self, _: &Game, _: Option<&Game>) -> TetrisAction {
        TetrisAction::H
    }
}
