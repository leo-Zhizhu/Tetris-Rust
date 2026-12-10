use crate::game::{board::DeadPiece, piece::ActivePiece};

/// Rate a board after a simulated lock. A lower score is better.
///
/// Tall columns, holes under blocks, and differences between neighboring
/// column heights raise the score. Clearing rows lowers it.
pub fn board_score(board: &DeadPiece, lines_cleared: usize) -> i32 {
    let mut heights = vec![0_i32; board.width()];
    let mut holes = 0;
    for col in 0..board.width() {
        let mut found_block = false;
        for row in (0..board.height()).rev() {
            if board.occupied(col, row) {
                if !found_block {
                    // The first block seen from the top gives the column height.
                    heights[col] = (row + 1) as i32;
                    found_block = true;
                }
            } else if found_block {
                // An empty cell counts as a hole only if a block is above it.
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

/// Score the board that would result from locking this piece in this position.
pub(super) fn score_landing(piece: &ActivePiece, board: &DeadPiece) -> Option<i32> {
    let cells = piece.cells();
    if !board.can_place(&cells) {
        return None;
    }
    for cell in cells {
        // A piece can travel through the spawn rows, but locking there tops out.
        if cell.y >= board.height() as i32 {
            return None;
        }
    }
    // Merge and clear rows on a copy so the live board remains available for
    // other candidate landings.
    let mut trial_board = board.clone();
    trial_board.merge(&cells);
    let lines_cleared = trial_board.clear_full_rows();
    Some(board_score(&trial_board, lines_cleared))
}
