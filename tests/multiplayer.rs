use std::path::Path;

use p5_tetris::{
    bot::{BotKind, TetrisAction::*},
    game::Game,
    input::{Action, parse_actions},
    multiplayer::MultiplayerGame,
    resources::Resources,
};

fn resources() -> Resources {
    let mut resources = Resources::load(Path::new("resources"));
    resources.config.width = 4;
    resources.config.random_seed = [5; 16];
    resources
}

fn bottom_rows(game: &Game, count: usize) -> Vec<String> {
    let mut rows = Vec::new();
    for row in 0..count {
        let mut text = String::new();
        for column in 0..4 {
            if game.dead().occupied(column, row) {
                text.push('o');
            } else {
                text.push('.');
            }
        }
        rows.push(text);
    }
    rows
}

#[test]
fn garbage_waits_for_expiry_and_lock() {
    let mut game = MultiplayerGame::new([resources(), resources()]);

    for action in parse_actions(b"H LH CCRH RH CH CRH CLH").unwrap() {
        game.step([action, Action::Wait]);
    }

    game.step([Action::Wait, Action::HardDrop]);
    assert_eq!(bottom_rows(&game.games()[1], 3), [".oo.", "oo..", "...."]);

    for _ in 0..9 {
        game.step([Action::Wait, Action::Wait]);
    }
    assert_eq!(bottom_rows(&game.games()[1], 3), [".oo.", "oo..", "...."]);

    game.step([Action::Wait, Action::HardDrop]);
    assert_eq!(
        bottom_rows(&game.games()[1], 7),
        ["oo.o", "oo.o", ".oo.", "oo..", ".oo.", ".oo.", "...."]
    );
}

#[test]
fn attack_cancels_pending_garbage() {
    let mut game = MultiplayerGame::new([resources(), resources()]);

    for action in parse_actions(b"CH LH CCCRR").unwrap() {
        game.step([action, action]);
    }
    game.step([Action::HardDrop, Action::Wait]);
    for _ in 0..9 {
        game.step([Action::Wait, Action::Wait]);
    }

    game.step([Action::Wait, Action::HardDrop]);
    assert_eq!(
        bottom_rows(&game.games()[1], 4),
        [".o..", ".oo.", "...o", "...."]
    );
    for _ in 0..10 {
        game.step([Action::Wait, Action::Wait]);
    }
    game.step([Action::HardDrop, Action::Wait]);
    assert_eq!(bottom_rows(&game.games()[0], 1), [".o.."]);
}

#[test]
fn versus_search_keeps_clearing_after_a_garbage_attack() {
    let resources = resources();
    let mut bot = BotKind::VersusSearch.build(&resources, 1, [5; 16]);
    let mut game = MultiplayerGame::new([resources.clone(), resources]);

    for action in [H, L, H, C, C, R, H, R, H, C, H, C, R, H, C, L, H] {
        let actions = [action, E];
        game.step(actions.map(Into::into));
        bot.update_with(&actions);
    }
    for action in [H, E, E, E, E, E, E, E, E, E, H] {
        let actions = [E, action];
        game.step(actions.map(Into::into));
        bot.update_with(&actions);
    }
    assert_eq!(bottom_rows(&game.games()[1], 2), ["oo.o", "oo.o"]);

    for _ in 0..150 {
        let actions = [E, bot.get_move()];
        game.step(actions.map(Into::into));
        bot.update_with(&actions);
        if game.games()[1].is_over() || game.games()[1].lines_cleared() >= 6 {
            break;
        }
    }
    assert!(!game.games()[1].is_over());
    assert!(game.games()[1].lines_cleared() >= 6);
}
