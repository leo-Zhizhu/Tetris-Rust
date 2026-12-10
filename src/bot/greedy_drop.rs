use super::{BotStrategy, TetrisAction, scoring::score_landing};
use crate::game::{Game, piece::ActivePiece, resources::Resources};

/// Looks for the best hard-drop landing reachable by moving sideways.
pub struct GreedyDrop;

impl BotStrategy for GreedyDrop {
    // Each decision starts from the current board, so there is no saved plan.
    fn new(_: &Resources) -> Self {
        Self
    }

    // Compare an immediate drop with dropping from each reachable column in
    // the piece's current rotation. Return just the first action for this tick.
    fn choose_move(&self, game: &Game, _: Option<&Game>) -> TetrisAction {
        let Some(piece) = game.active() else {
            return TetrisAction::E;
        };
        let board = game.dead();
        // Project a copy straight down and score the board after it locks.
        // An invalid landing gets the worst possible score.
        let drop_score = |mut candidate: ActivePiece| {
            candidate.hard_drop(board);
            score_landing(&candidate, board).unwrap_or(i32::MAX)
        };

        // Start with a drop in place. On a tie, keep the first choice already found.
        let mut best = drop_score(piece.clone());
        let mut action = TetrisAction::H;
        for (dx, direction) in [(-1, TetrisAction::L), (1, TetrisAction::R)] {
            let mut candidate = piece.clone();
            // Walk one column at a time until the piece hits a wall or pile.
            // Drop a copy so the next test can continue from the same height.
            while candidate.try_translate(dx, 0, board) {
                let score = drop_score(candidate.clone());
                if score < best {
                    best = score;
                    action = direction;
                }
            }
        }
        // If a better landing is to one side, send one step in that direction.
        // The bot will score the new position again on the next tick.
        action
    }
}
