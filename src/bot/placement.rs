use std::{cell::RefCell, collections::VecDeque};

use super::{TetrisAction, scoring::board_after_landing};
use crate::game::{
    Game,
    board::DeadPiece,
    piece::{ActivePiece, Point},
    resources::GameConfig,
    step_piece,
};

pub(super) struct Placement {
    cells: [Point; 4],
    pub board: DeadPiece,
    pub lines: usize,
    pub actions: Vec<TetrisAction>,
}

pub(super) fn placements(
    piece: &ActivePiece,
    board: &DeadPiece,
    config: &GameConfig,
    rotation_count: usize,
) -> Vec<Placement> {
    use TetrisAction::{C, L, R, W};

    let mut placements = Vec::new();
    let rotations: [&[TetrisAction]; 4] = [&[], &[C], &[W], &[C, C]];
    for &turns in &rotations[..rotation_count] {
        let mut rotated = piece.clone();
        let mut actions = Vec::new();
        let mut locked = false;
        for &turn in turns {
            actions.push(turn);
            locked = step_piece(&mut rotated, board, config, turn.into());
            if locked {
                break;
            }
        }
        if locked {
            record(&mut placements, &rotated, board, actions);
            continue;
        }
        record_drop(&mut placements, &rotated, board, &actions);

        for direction in [L, R] {
            let mut moved = rotated.clone();
            let mut path = actions.clone();
            loop {
                let x = moved.origin().x;
                let locked = step_piece(&mut moved, board, config, direction.into());
                path.push(direction);
                if locked {
                    record(&mut placements, &moved, board, path);
                    break;
                }
                if moved.origin().x == x {
                    break;
                }
                record_drop(&mut placements, &moved, board, &path);
            }
        }
    }
    placements
}

fn record_drop(
    placements: &mut Vec<Placement>,
    piece: &ActivePiece,
    board: &DeadPiece,
    path: &[TetrisAction],
) {
    let mut landed = piece.clone();
    landed.hard_drop(board);
    let mut actions = path.to_vec();
    actions.push(TetrisAction::H);
    record(placements, &landed, board, actions);
}

fn record(
    placements: &mut Vec<Placement>,
    piece: &ActivePiece,
    board: &DeadPiece,
    actions: Vec<TetrisAction>,
) {
    let mut cells = piece.cells();
    cells.sort_unstable_by_key(|cell| (cell.x, cell.y));
    if let Some(existing) = placements.iter_mut().find(|p| p.cells == cells) {
        if actions.len() < existing.actions.len() {
            existing.actions = actions;
        }
        return;
    }
    if let Some((board, lines)) = board_after_landing(piece, board) {
        placements.push(Placement {
            cells,
            board,
            lines,
            actions,
        });
    }
}

#[derive(Default)]
pub(super) struct PlacementPlan {
    actions: RefCell<VecDeque<TetrisAction>>,
}

impl PlacementPlan {
    pub fn choose(
        &self,
        game: &Game,
        config: &GameConfig,
        rotation_count: usize,
        pick: impl FnOnce(Vec<Placement>) -> Option<Placement>,
    ) -> TetrisAction {
        let Some(piece) = game.active() else {
            return TetrisAction::E;
        };
        let mut actions = self.actions.borrow_mut();
        if actions.is_empty() {
            *actions = match pick(placements(piece, game.dead(), config, rotation_count)) {
                Some(placement) => placement.actions.into(),
                None => VecDeque::from([TetrisAction::H]),
            };
        }
        actions[0]
    }

    pub fn observe(&mut self, action: TetrisAction) {
        let actions = self.actions.get_mut();
        if actions.pop_front() != Some(action) {
            actions.clear();
        }
    }
}
