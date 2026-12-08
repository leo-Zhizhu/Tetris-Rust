use std::{
    fs, io,
    path::Path,
    time::{Duration, Instant},
};

use mio::{Events, Poll, Token};

use crate::{bot::TetrisAction, multiplayer::MultiplayerGame, protocol, resources::Resources};

use super::connection::Connection;

#[derive(Clone, Copy)]
pub(super) enum Outcome {
    Winner(usize),
    Draw,
}

pub(super) struct Session {
    peers: [Option<Connection>; 2],
    poll: Poll,
    events: Events,
}

impl Session {
    pub fn new(first: Connection, second: Connection) -> io::Result<Self> {
        let poll = Poll::new()?;
        let mut peers = [Some(first), Some(second)];
        for (player, peer) in peers.iter_mut().enumerate() {
            peer.as_mut()
                .unwrap()
                .register(poll.registry(), Token(player))?;
        }
        Ok(Self {
            peers,
            poll,
            events: Events::with_capacity(8),
        })
    }

    pub fn play(
        &mut self,
        resources: &Resources,
        max_ticks: usize,
        trace_path: &Path,
    ) -> io::Result<Outcome> {
        let seed = u128::from_le_bytes(resources.config.random_seed);
        for player in 0..2 {
            self.send(player, &format!("GAME_START {player} {seed}\n"));
        }
        let mut game = MultiplayerGame::new([resources.clone(), resources.clone()]);
        let mut trace = [String::new(), String::new()];
        let mut slots = [None, None];
        let mut tick = 0;
        let interval = Duration::from_secs_f64(1.0 / 60.0);
        let mut deadline = Instant::now() + interval;

        let outcome = loop {
            match (self.peers[0].is_some(), self.peers[1].is_some()) {
                (true, false) => break Outcome::Winner(0),
                (false, true) => break Outcome::Winner(1),
                (false, false) => break Outcome::Draw,
                (true, true) => {}
            }
            let now = Instant::now();
            if now < deadline {
                self.poll_io(deadline - now, Some(&mut slots))?;
                continue;
            }

            let first = slots[0].take().unwrap_or(TetrisAction::E);
            let second = slots[1].take().unwrap_or(TetrisAction::E);
            game.step([first.into(), second.into()]);
            let first = first as u8 as char;
            let second = second as u8 as char;
            trace[0].push(first);
            trace[1].push(second);
            let frame = format!("FRAME {tick} {first} {second}\n");
            self.send(0, &frame);
            self.send(1, &frame);
            tick += 1;
            if tick == max_ticks {
                break Outcome::Draw;
            }
            match (game.games()[0].is_over(), game.games()[1].is_over()) {
                (true, true) => break Outcome::Draw,
                (true, false) => break Outcome::Winner(1),
                (false, true) => break Outcome::Winner(0),
                (false, false) => {}
            }
            deadline += interval;
            // Give ready sockets a turn even if the game is catching up.
            self.poll_io(Duration::ZERO, Some(&mut slots))?;
        };

        if let Err(error) = fs::write(trace_path, format!("{}\n{}\n", trace[0], trace[1])) {
            eprintln!("could not write game trace: {error}");
        }
        Ok(outcome)
    }

    pub fn finish(&mut self, outcome: Outcome) -> io::Result<()> {
        for player in 0..2 {
            let result = match outcome {
                Outcome::Winner(winner) if winner == player => "WIN",
                Outcome::Winner(_) => "LOSS",
                Outcome::Draw => "DRAW",
            };
            self.send(player, &format!("GAMEOVER {result}\n"));
        }

        // Deliver the result before closing. The client may send one last
        // INPUT in response to the final FRAME while it reads the result.
        let deadline = Instant::now() + Duration::from_secs(1);
        while self.peers.iter().any(Option::is_some) {
            for peer in &mut self.peers {
                if let Some(connection) = peer {
                    if connection.finish_writing().is_err() {
                        *peer = None;
                    }
                }
            }
            let now = Instant::now();
            if now >= deadline || self.peers.iter().all(Option::is_none) {
                break;
            }
            self.poll_io(deadline - now, None)?;
        }
        Ok(())
    }

    fn send(&mut self, player: usize, message: &str) {
        if let Some(peer) = &mut self.peers[player] {
            peer.queue(message);
            if peer.pending_bytes() > 16 * 1024
                || peer.flush(self.poll.registry(), Token(player)).is_err()
            {
                self.peers[player] = None;
            }
        }
    }

    fn poll_io(
        &mut self,
        timeout: Duration,
        mut slots: Option<&mut [Option<TetrisAction>; 2]>,
    ) -> io::Result<()> {
        match self.poll.poll(&mut self.events, Some(timeout)) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::Interrupted => return Ok(()),
            Err(error) => return Err(error),
        }
        for event in &self.events {
            let token = event.token();
            let player = token.0;
            let Some(peer) = &mut self.peers[player] else {
                continue;
            };
            if event.is_readable() || event.is_read_closed() || event.is_error() {
                match peer.read_lines() {
                    Ok(lines) => {
                        for line in lines {
                            if let Some(slots) = &mut slots {
                                let mut fields = line.split_ascii_whitespace();
                                if slots[player].is_none() && fields.next() == Some("INPUT") {
                                    let action = protocol::parse_action(fields.next());
                                    if fields.next().is_none() {
                                        slots[player] = action.ok();
                                    }
                                }
                            }
                        }
                    }
                    Err(_) => {
                        self.peers[player] = None;
                        continue;
                    }
                }
            }
            if (event.is_writable() || event.is_write_closed())
                && peer.flush(self.poll.registry(), token).is_err()
            {
                self.peers[player] = None;
            }
        }
        Ok(())
    }
}
