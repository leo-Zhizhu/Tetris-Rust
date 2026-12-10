use std::{
    fs, io,
    path::Path,
    time::{Duration, Instant},
};

use mio::{Events, Poll, Token};

use crate::{
    bot::TetrisAction,
    game::resources::Resources,
    network::{TICK_INTERVAL, messages},
};

use super::{
    connection::Connection,
    game::{Match, Outcome, outcome_for_missing},
};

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
        let mut game = Match::new(resources, max_ticks);
        for player in 0..2 {
            self.send(player, &game.start_message(player));
        }
        let mut slots = [None, None];
        let mut deadline = Instant::now() + TICK_INTERVAL;

        let outcome = loop {
            if let Some(outcome) =
                outcome_for_missing([self.peers[0].is_none(), self.peers[1].is_none()])
            {
                break outcome;
            }
            let now = Instant::now();
            if now < deadline {
                self.poll_io(deadline - now, Some(&mut slots))?;
                continue;
            }

            let first = slots[0].take().unwrap_or(TetrisAction::E);
            let second = slots[1].take().unwrap_or(TetrisAction::E);
            let (frame, outcome) = game.step([first, second]);
            self.send(0, &frame);
            self.send(1, &frame);
            if let Some(outcome) = outcome {
                break outcome;
            }
            deadline += TICK_INTERVAL;
            // Give ready sockets a turn even if the game is catching up.
            self.poll_io(Duration::ZERO, Some(&mut slots))?;
        };

        if let Err(error) = fs::write(trace_path, game.trace()) {
            eprintln!("could not write game trace: {error}");
        }
        Ok(outcome)
    }

    pub fn finish(&mut self, outcome: Outcome) -> io::Result<()> {
        for player in 0..2 {
            self.send(player, &outcome.message(player));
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
                                if slots[player].is_none() {
                                    slots[player] = messages::parse_input(&line);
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
