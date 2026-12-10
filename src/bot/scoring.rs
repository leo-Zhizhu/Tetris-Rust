use crate::game::{board::DeadPiece, piece::ActivePiece};

pub fn board_score(board: &DeadPiece, lines_cleared: usize) -> i32 {
    let mut heights = vec![0_i32; board.width()];
    let mut holes = 0;
    for col in 0..board.width() {
        let mut found_block = false;
        for row in (0..board.height()).rev() {
            if board.occupied(col, row) {
                if !found_block {
                    heights[col] = (row + 1) as i32;
                    found_block = true;
                }
            } else if found_block {
                holes += 1;
            }
        }
    }
    let mut total_height = 0;
    for &height in &heights {
        total_height += height;
    }
    let mut unevenness = 0;
    for pair in heights.windows(2) {
        unevenness += (pair[0] - pair[1]).abs();
    }
    5 * total_height + 20 * holes + 3 * unevenness - 8 * lines_cleared as i32
}

pub(super) fn stack_height(board: &DeadPiece) -> usize {
    for row in (0..board.height()).rev() {
        for col in 0..board.width() {
            if board.occupied(col, row) {
                return row + 1;
            }
        }
    }
    0
}

pub(super) fn attack_score(board: &DeadPiece, lines: usize) -> i32 {
    let attack_bonus = match lines {
        0 => 0,
        1 => -5,
        2 => 32,
        3 => 75,
        _ => 120,
    };
    let height = stack_height(board) as i32;
    let mut well_height = 0;
    for row in (0..board.height()).rev() {
        if board.occupied(board.width() - 1, row) {
            well_height = (row + 1) as i32;
            break;
        }
    }
    let danger = (height - board.height() as i32 / 2).max(0);
    board_score(board, lines) + 3 * height + 6 * well_height + 25 * danger - attack_bonus
}

pub(super) fn score_landing(piece: &ActivePiece, board: &DeadPiece) -> Option<i32> {
    let (board, lines_cleared) = board_after_landing(piece, board)?;
    Some(board_score(&board, lines_cleared))
}

pub(super) fn board_after_landing(
    piece: &ActivePiece,
    board: &DeadPiece,
) -> Option<(DeadPiece, usize)> {
    let cells = piece.cells();
    if !board.can_place(&cells) {
        return None;
    }
    for cell in cells {
        if cell.y >= board.height() as i32 {
            return None;
        }
    }
    let mut trial_board = board.clone();
    trial_board.merge(&cells);
    let lines_cleared = trial_board.clear_full_rows();
    Some((trial_board, lines_cleared))
}
