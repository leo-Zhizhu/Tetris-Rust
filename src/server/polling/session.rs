use std::{
    io,
    time::{Duration, Instant},
};

use mio::{Events, Poll, Token};

use crate::{
    bot::TetrisAction,
    game::resources::Resources,
    network::{TICK_INTERVAL, messages},
};

use super::{
    super::{
        match_state::{EndReason, Match, MatchEnd, Outcome, outcome_for_missing},
        metrics::MatchFiles,
        tick_stats::TickStats,
    },
    connection::Connection,
};

pub(in crate::server) struct Session {
    peers: [Option<Connection>; 2],
    poll: Poll,
    events: Events,
}

pub(in crate::server) struct FinishedGame {
    pub end: MatchEnd,
    game: Match,
    stats: Option<TickStats>,
}

impl FinishedGame {
    pub fn write_files(self, files: &MatchFiles) {
        files.write(self.game, self.stats);
    }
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
        track_ticks: bool,
    ) -> io::Result<FinishedGame> {
        let mut game = Match::new(resources, max_ticks);
        for player in 0..2 {
            self.send(player, &game.start_message(player));
        }
        let mut stats = track_ticks.then(TickStats::default);
        let mut slots = [None, None];
        let mut woke = Instant::now();
        let mut deadline = woke + TICK_INTERVAL;

        let end = loop {
            let now = if woke < deadline {
                Instant::now()
            } else {
                woke
            };
            if let Some(outcome) =
                outcome_for_missing([self.peers[0].is_none(), self.peers[1].is_none()])
            {
                break MatchEnd {
                    outcome,
                    reason: EndReason::Disconnect,
                };
            }
            if now < deadline {
                woke = self.poll_io(deadline - now, Some(&mut slots))?;
                continue;
            }

            if let Some(stats) = &mut stats {
                stats.record(now);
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
            woke = self.poll_io(Duration::ZERO, Some(&mut slots))?;
        };

        if let Err(error) = self.send_game_over(end.outcome) {
            for peer in &mut self.peers {
                if peer.as_ref().is_some_and(|peer| peer.pending_bytes() > 0) {
                    *peer = None;
                }
            }
            eprintln!("could not send game over: {error}");
        }
        Ok(FinishedGame { end, game, stats })
    }

    fn send_game_over(&mut self, outcome: Outcome) -> io::Result<()> {
        for player in 0..2 {
            self.send(player, &outcome.message(player));
        }

        let deadline = Instant::now() + Duration::from_secs(1);
        loop {
            for peer in &mut self.peers {
                if let Some(connection) = peer {
                    if connection.finish_writing().is_err() {
                        *peer = None;
                    }
                }
            }
            let now = Instant::now();
            if self
                .peers
                .iter()
                .flatten()
                .all(|peer| peer.pending_bytes() == 0)
            {
                return Ok(());
            }
            if now >= deadline {
                return Err(io::ErrorKind::TimedOut.into());
            }
            self.poll_io(deadline - now, None)?;
        }
    }

    pub fn drain(&mut self) -> io::Result<()> {
        let deadline = Instant::now() + Duration::from_secs(1);
        while self.peers.iter().any(Option::is_some) {
            let now = Instant::now();
            if now >= deadline {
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
    ) -> io::Result<Instant> {
        let polled = self.poll.poll(&mut self.events, Some(timeout));
        let woke = Instant::now();
        match polled {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::Interrupted => return Ok(woke),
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
        Ok(woke)
    }
}
