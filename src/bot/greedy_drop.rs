use super::{BotStrategy, TetrisAction, scoring::score_landing};
use crate::game::{Game, piece::ActivePiece, resources::Resources};

pub struct GreedyDrop;

impl BotStrategy for GreedyDrop {
    fn new(_: &Resources) -> Self {
        Self
    }

    fn choose_move(&self, game: &Game, _: Option<&Game>) -> TetrisAction {
        let Some(piece) = game.active() else {
            return TetrisAction::E;
        };
        let board = game.dead();
        let drop_score = |mut candidate: ActivePiece| {
            candidate.hard_drop(board);
            score_landing(&candidate, board).unwrap_or(i32::MAX)
        };

        let mut best = drop_score(piece.clone());
        let mut action = TetrisAction::H;
        for (dx, direction) in [(-1, TetrisAction::L), (1, TetrisAction::R)] {
            let mut candidate = piece.clone();
            while candidate.try_translate(dx, 0, board) {
                let score = drop_score(candidate.clone());
                if score < best {
                    best = score;
                    action = direction;
                }
            }
        }
        action
    }
}
