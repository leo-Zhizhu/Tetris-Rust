use std::time::Duration;

use crate::{
    bot::TetrisAction,
    game::{multiplayer::MultiplayerGame, resources::Resources},
};

pub(super) const TICK_INTERVAL: Duration = Duration::from_nanos(16_666_667);

#[derive(Clone, Copy)]
pub(super) enum Outcome {
    Winner(usize),
    Draw,
}

impl Outcome {
    pub fn message(self, player: usize) -> &'static str {
        match self {
            Self::Winner(winner) if winner == player => "GAMEOVER WIN\n",
            Self::Winner(_) => "GAMEOVER LOSS\n",
            Self::Draw => "GAMEOVER DRAW\n",
        }
    }
}

pub(super) fn outcome_for_missing(missing: [bool; 2]) -> Option<Outcome> {
    match missing {
        [true, true] => Some(Outcome::Draw),
        [true, false] => Some(Outcome::Winner(1)),
        [false, true] => Some(Outcome::Winner(0)),
        [false, false] => None,
    }
}

pub(super) struct Match {
    game: MultiplayerGame,
    trace: [String; 2],
    tick: usize,
    max_ticks: usize,
    seed: u128,
}

impl Match {
    pub fn new(resources: &Resources, max_ticks: usize) -> Self {
        Self {
            game: MultiplayerGame::new([resources.clone(), resources.clone()]),
            trace: [String::new(), String::new()],
            tick: 0,
            max_ticks,
            seed: u128::from_le_bytes(resources.config.random_seed),
        }
    }

    pub fn start_message(&self, player: usize) -> String {
        format!("GAME_START {player} {}\n", self.seed)
    }

    pub fn step(&mut self, actions: [TetrisAction; 2]) -> (String, Option<Outcome>) {
        self.game.step([actions[0].into(), actions[1].into()]);
        let first = actions[0] as u8 as char;
        let second = actions[1] as u8 as char;
        self.trace[0].push(first);
        self.trace[1].push(second);
        let frame = format!("FRAME {} {first} {second}\n", self.tick);
        self.tick += 1;
        let outcome = if self.tick == self.max_ticks {
            Some(Outcome::Draw)
        } else {
            outcome_for_missing([
                self.game.games()[0].is_over(),
                self.game.games()[1].is_over(),
            ])
        };
        (frame, outcome)
    }

    pub fn trace(&self) -> String {
        format!("{}\n{}\n", self.trace[0], self.trace[1])
    }
}
