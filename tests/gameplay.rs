use std::path::Path;

use p5_tetris::{
    dead_piece::DeadPiece, game::Game, input::Action, piece::PieceKind, resources::Resources,
};

#[test]
fn gravity_and_lock() {
    let mut game = Game::new(Resources::load(Path::new("resources")));

    for _ in 0..19 {
        game.step(Action::Wait);
    }
    assert_eq!(game.active().unwrap().origin().y, 20);
    game.step(Action::Wait);
    assert_eq!(game.active().unwrap().origin().y, 19);

    for _ in 0..394 {
        game.step(Action::Wait);
    }
    assert_eq!(game.active().unwrap().kind(), PieceKind::L);
    assert!(game.step(Action::Wait));
    assert!(game.dead().occupied(3, 0));
    assert_eq!(game.active().unwrap().kind(), PieceKind::T);
}

#[test]
fn rows_clear() {
    let input = [
        "o.........",
        "oooooooooo",
        "..o.......",
        "oooooooooo",
        "....o.....",
        ".....o....",
    ];
    let mut grid = [[false; 10]; 20];
    for row in 0..6 {
        for column in 0..10 {
            grid[row][column] = input[row].as_bytes()[column] == b'o';
        }
    }
    let mut board = DeadPiece::from_grid(&grid);
    assert_eq!(board.clear_full_rows(), 2);

    let expected = [
        "o.........",
        "..o.......",
        "....o.....",
        ".....o....",
        "..........",
        "..........",
    ];
    for (row, text) in expected.iter().enumerate() {
        for (column, byte) in text.bytes().enumerate() {
            assert_eq!(board.occupied(column, row), byte == b'o');
        }
    }
}
