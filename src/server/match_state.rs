use crate::{
    bot::TetrisAction,
    game::{multiplayer::MultiplayerGame, resources::Resources},
    network::messages::{GameResult, frame_line, game_start_line},
};

#[derive(Clone, Copy, Debug)]
pub(super) enum Outcome {
    Winner(usize),
    Draw,
}

#[derive(Clone, Copy)]
pub(super) enum EndReason {
    TopOut,
    TickCap,
    Disconnect,
}

impl EndReason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::TopOut => "top_out",
            Self::TickCap => "tick_cap",
            Self::Disconnect => "disconnect",
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct MatchEnd {
    pub outcome: Outcome,
    pub reason: EndReason,
}

impl Outcome {
    pub fn message(self, player: usize) -> String {
        match self {
            Self::Winner(winner) if winner == player => GameResult::Win,
            Self::Winner(_) => GameResult::Loss,
            Self::Draw => GameResult::Draw,
        }
        .game_over_line()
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
        game_start_line(player, self.seed)
    }

    pub fn step(&mut self, actions: [TetrisAction; 2]) -> (String, Option<MatchEnd>) {
        self.game.step([actions[0].into(), actions[1].into()]);
        self.trace[0].push(actions[0] as u8 as char);
        self.trace[1].push(actions[1] as u8 as char);
        let frame = frame_line(self.tick, actions);
        self.tick += 1;
        let outcome = if self.tick == self.max_ticks {
            Some(MatchEnd {
                outcome: Outcome::Draw,
                reason: EndReason::TickCap,
            })
        } else {
            outcome_for_missing([
                self.game.games()[0].is_over(),
                self.game.games()[1].is_over(),
            ])
            .map(|outcome| MatchEnd {
                outcome,
                reason: EndReason::TopOut,
            })
        };
        (frame, outcome)
    }

    pub fn trace(&self) -> String {
        format!("{}\n{}\n", self.trace[0], self.trace[1])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn both_players_top_out_on_the_twelfth_hard_drop() {
        let mut game = Match::new(&Resources::load(Path::new("resources")), 20);
        let drops = [TetrisAction::H; 2];
        for _ in 0..11 {
            assert!(game.step(drops).1.is_none());
        }
        let (frame, end) = game.step(drops);
        assert_eq!(frame, "FRAME 11 H H\n");
        let end = end.unwrap();
        assert!(matches!(end.reason, EndReason::TopOut));
        assert_eq!(end.outcome.message(0), "GAMEOVER DRAW\n");
        assert_eq!(end.outcome.message(1), "GAMEOVER DRAW\n");
    }
}
