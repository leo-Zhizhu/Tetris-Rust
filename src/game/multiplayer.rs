use std::collections::VecDeque;

use rand::{Rng, SeedableRng};
use rand_xoshiro::Xoshiro128PlusPlus;

use super::{Game, action::Action, resources::Resources};

#[derive(Clone)]
struct Garbage {
    rows: usize,
    timer: u32,
}

#[derive(Clone)]
pub(crate) struct Incoming {
    batches: VecDeque<Garbage>,
    rng: Xoshiro128PlusPlus,
}

impl Incoming {
    pub(crate) fn new(seed: [u8; 16]) -> Self {
        Self {
            batches: VecDeque::new(),
            rng: Xoshiro128PlusPlus::from_seed(seed),
        }
    }

    pub(crate) fn rows(&self) -> usize {
        self.batches.iter().map(|batch| batch.rows).sum()
    }

    pub(crate) fn ready_after(&self, ticks: u32) -> usize {
        self.batches
            .iter()
            .take_while(|batch| batch.timer <= ticks)
            .map(|batch| batch.rows)
            .sum()
    }

    pub(crate) fn cancel(&mut self, mut attack: usize) -> usize {
        while attack > 0 {
            let Some(batch) = self.batches.front_mut() else {
                break;
            };
            let cancelled = attack.min(batch.rows);
            attack -= cancelled;
            batch.rows -= cancelled;
            if batch.rows == 0 {
                self.batches.pop_front();
            }
        }
        attack
    }

    pub(crate) fn apply_due(&mut self, game: &mut Game) {
        while !game.is_over() && self.batches.front().is_some_and(|batch| batch.timer == 0) {
            let batch = self.batches.pop_front().unwrap();
            let hole = self.rng.next_u32() as usize % game.dead().width();
            game.add_garbage(batch.rows, hole);
        }
    }

    pub(crate) fn elapse(&mut self, ticks: u32) {
        for batch in &mut self.batches {
            batch.timer -= batch.timer.min(ticks);
        }
    }
}

pub(crate) fn attack_for(cleared: usize) -> usize {
    if cleared > 1 { cleared - 1 } else { 0 }
}

pub struct MultiplayerGame {
    games: [Game; 2],
    incoming: [Incoming; 2],
    garbage_queue_time: u32,
}

impl MultiplayerGame {
    pub fn new(resources: [Resources; 2]) -> Self {
        let garbage_queue_time = resources[0].config.garbage_queue_time;
        let incoming = std::array::from_fn(|i| Incoming::new(resources[i].config.random_seed));
        Self {
            games: resources.map(Game::new),
            incoming,
            garbage_queue_time,
        }
    }

    pub fn games(&self) -> &[Game; 2] {
        &self.games
    }

    pub(crate) fn incoming(&self, player: usize) -> &Incoming {
        &self.incoming[player]
    }

    pub fn step(&mut self, actions: [Action; 2]) {
        let mut locked = [false; 2];
        let mut outgoing = [0; 2];
        for i in 0..2 {
            let before = self.games[i].lines_cleared();
            locked[i] = self.games[i].step(actions[i]);
            let cleared = self.games[i].lines_cleared() - before;
            outgoing[i] = attack_for(cleared);
        }

        for i in 0..2 {
            outgoing[i] = self.incoming[i].cancel(outgoing[i]);
        }
        for i in 0..2 {
            if outgoing[i] > 0 {
                self.incoming[1 - i].batches.push_back(Garbage {
                    rows: outgoing[i],
                    timer: self.garbage_queue_time,
                });
            }
        }

        for i in 0..2 {
            if locked[i] {
                self.incoming[i].apply_due(&mut self.games[i]);
            }
            self.incoming[i].elapse(1);
        }
    }
}
