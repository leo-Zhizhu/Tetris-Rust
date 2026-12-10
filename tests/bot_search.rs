use std::{path::Path, sync::Arc, time::Instant};

use p5_tetris::{
    bot::{
        TetrisAction,
        search::{SearchContext, SearchLimits},
        simulation::SimulationControl,
    },
    dead_piece::DeadPiece,
    game::step_piece,
    piece::{ActivePiece, PieceKind, Point, Rotation},
    resources::Resources,
};

#[test]
fn bounded_workers_find_the_counterclockwise_shortcut() {
    let resources = Arc::new(Resources::load(Path::new("resources")));
    let mut board = [[false; 10]; 20];
    board[..3].fill([true, true, true, false, false, true, true, true, true, true]);
    let context = Arc::new(SearchContext {
        board: DeadPiece::from_grid(&board),
        piece: ActivePiece::from_pose(
            PieceKind::J,
            resources.definition(PieceKind::J).clone(),
            Point { x: 4, y: 5 },
            Rotation::Spawn,
        ),
    });
    let pool = SimulationControl::new(resources);
    let mut limits = SearchLimits {
        max_depth: 2,
        deadline: Some(Instant::now()),
    };
    assert!(
        pool.search_with_limits(Arc::clone(&context), limits)
            .is_none()
    );

    limits.deadline = None;
    let result = pool.search_with_limits(context, limits).unwrap();
    assert_eq!(result.actions, [TetrisAction::W, TetrisAction::H]);
}

#[test]
fn search_can_descend_then_slide_into_a_gap() {
    let resources = Arc::new(Resources::load(Path::new("resources")));
    let mut board = [[false; 10]; 20];
    board[0] = [
        true, true, false, false, false, false, true, true, true, true,
    ];
    board[1] = board[0];
    board[2] = [true, true, true, true, false, false, true, true, true, true];
    let context = Arc::new(SearchContext {
        board: DeadPiece::from_grid(&board),
        piece: ActivePiece::from_pose(
            PieceKind::O,
            resources.definition(PieceKind::O).clone(),
            Point { x: 4, y: 4 },
            Rotation::Spawn,
        ),
    });
    let pool = SimulationControl::new(Arc::clone(&resources));
    let plan = pool.search(Arc::clone(&context)).unwrap();
    let mut piece = context.piece.clone();
    let mut locked = false;
    for action in plan.actions {
        locked = step_piece(&mut piece, &context.board, &resources.config, action.into());
        if locked {
            break;
        }
    }
    assert!(locked);
    let mut board = context.board.clone();
    board.merge(&piece.cells());
    for row in 0..3 {
        for column in 0..10 {
            assert_eq!(board.occupied(column, row), column != 4 && column != 5);
        }
    }
}
