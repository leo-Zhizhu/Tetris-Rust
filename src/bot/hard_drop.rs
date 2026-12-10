use super::{BotStrategy, TetrisAction};
use crate::game::{Game, resources::Resources};

pub struct HardDrop;

impl BotStrategy for HardDrop {
    fn new(_: &Resources) -> Self {
        Self
    }

    fn choose_move(&self, _: &Game, _: Option<&Game>) -> TetrisAction {
        TetrisAction::H
    }
}
