use std::path::Path;

use p5_tetris::{
    bot::{BotStrategy, GreedyDrop, Jitter, Lag, PathSearchBot, SinglePlayerBot, TetrisAction},
    game::Game,
    resources::Resources,
};

#[test]
fn single_player_clears_40_lines() {
    let mut game = Game::new(Resources::load(Path::new("resources")));
    let mut bot = PathSearchBot::new(Path::new("resources"));

    for _ in 0..20_000 {
        if game.is_over() || game.lines_cleared() >= 40 {
            break;
        }
        let action = bot.get_move();
        game.step(action.into());
        bot.update_with(action);
    }
    assert!(game.lines_cleared() >= 40, "too few lines");
}

#[test]
fn slow_bots_follow_their_wait_patterns() {
    let resources = Resources::load(Path::new("resources"));
    let mut lag = Lag::new(&resources);
    let mut game = Game::new(resources.clone());
    let first = lag.choose_move(&game, None);
    game.step(first.into());
    lag.observe_move(first, &game);
    let queued = GreedyDrop.choose_move(&game, None);

    for _ in 0..11 {
        let action = lag.choose_move(&game, None);
        assert_eq!(action, TetrisAction::E);
        game.step(action.into());
        lag.observe_move(action, &game);
    }
    assert_eq!(lag.choose_move(&game, None), queued);

    let mut jitter = Jitter::new(&resources);
    let mut game = Game::new(resources);
    for expected in [false, false, false, true, false, false, true, true, true] {
        let action = jitter.choose_move(&game, None);
        assert_eq!(action == TetrisAction::E, expected);
        game.step(action.into());
        jitter.observe_move(action, &game);
    }
}
