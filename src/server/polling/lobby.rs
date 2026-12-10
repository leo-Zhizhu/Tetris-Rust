use std::{
    collections::{HashMap, HashSet},
    fs,
    io::{self, Write},
    net::SocketAddr,
    path::PathBuf,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use mio::{Events, Interest, Poll, Token, net::TcpListener};

use crate::network::messages::{ERR, LobbyCommand, OK, QUEUING, parse_lobby_command};

use super::{
    super::{
        leaderboard::Leaderboard,
        match_state::MatchEnd,
        matchmaking::{Matchmaker, MatchmakingPolicy, Ticket},
        metrics::{self, MatchInfo, MatchLog, ServerOptions},
    },
    Connection, MATCH_FINISHED, MatchWorkers,
};

const LISTENER: Token = Token(0);

struct Peer {
    connection: Connection,
}

struct Lobby {
    peers: HashMap<Token, Peer>,
    waiting: Matchmaker<Token>,
    busy: HashSet<String>,
    board: Leaderboard,
    policy: MatchmakingPolicy,
    match_log: Option<(fs::File, MatchLog)>,
}

impl Lobby {
    fn command(&mut self, token: Token, peer: &mut Peer, line: &str) {
        let reply = match parse_lobby_command(line) {
            Some(LobbyCommand::Register(name)) => {
                if self.board.register(name).is_ok() {
                    OK
                } else {
                    ERR
                }
            }
            Some(LobbyCommand::Leaderboard) => {
                peer.connection.queue(&self.board.response());
                return;
            }
            Some(LobbyCommand::Matchmake(name))
                if !self.waiting.contains(token) && !self.busy.contains(name) =>
            {
                if let Some(elo) = self.board.elo(name) {
                    self.busy.insert(name.to_owned());
                    self.waiting
                        .enqueue(token, name.to_owned(), elo, Instant::now());
                    QUEUING
                } else {
                    ERR
                }
            }
            _ => ERR,
        };
        peer.connection.queue(reply);
        peer.connection.queue("\n");
    }

    fn record_match(&mut self, info: &MatchInfo, end: Option<MatchEnd>) {
        let names = info.players();
        if let Some(end) = end {
            self.board.record_result(info, end.outcome);
        }
        for name in names {
            self.busy.remove(name);
        }
        if let Some((_, log)) = &mut self.match_log {
            log.finished(self.policy, info, end);
        }
    }

    fn detach(&mut self, ticket: &Ticket<Token>, registry: &mio::Registry) -> io::Result<Peer> {
        let mut peer = self.peers.remove(&ticket.peer).unwrap();
        if let Err(error) = peer.connection.deregister(registry) {
            self.busy.remove(&ticket.name);
            return Err(error);
        }
        Ok(peer)
    }

    fn restore_peer(
        &mut self,
        ticket: Ticket<Token>,
        mut peer: Peer,
        registry: &mio::Registry,
        now: Instant,
    ) {
        if peer.connection.register(registry, ticket.peer).is_ok() {
            self.peers.insert(ticket.peer, peer);
            self.waiting.restore(ticket, now);
        } else {
            self.busy.remove(&ticket.name);
        }
    }

    fn poll_timeout(&self, workers: Option<Duration>) -> Option<Duration> {
        let deadline = self
            .waiting
            .next_check()
            .into_iter()
            .chain(self.match_log.as_ref().and_then(|(_, log)| log.deadline()))
            .min();
        let Some(deadline) = deadline else {
            return workers;
        };
        let wait = deadline
            .checked_duration_since(Instant::now())
            .unwrap_or_default();
        Some(workers.map_or(wait, |worker| worker.min(wait)))
    }
}

pub(in crate::server) fn run_lobby<W: MatchWorkers>(
    address: SocketAddr,
    options: ServerOptions,
    start_workers: impl FnOnce(&mio::Registry) -> io::Result<W>,
) -> io::Result<()> {
    fs::create_dir_all(&options.trace_dir)?;
    if let Some(path) = &options.tick_stats {
        fs::create_dir_all(path)?;
    }
    let match_log = if let Some(path) = &options.match_stats {
        if let Some(parent) = metrics::parent(path) {
            fs::create_dir_all(parent)?;
        }
        Some((fs::File::create(path)?, MatchLog::default()))
    } else {
        None
    };
    let mut lobby = Lobby {
        peers: HashMap::new(),
        waiting: Matchmaker::new(options.matchmaking),
        policy: options.matchmaking,
        match_log,
        busy: HashSet::new(),
        board: Leaderboard::load(PathBuf::from("leaderboard.json"))?,
    };
    let mut listener = TcpListener::bind(address)?;
    let mut poll = Poll::new()?;
    poll.registry()
        .register(&mut listener, LISTENER, Interest::READABLE)?;
    let mut workers = start_workers(poll.registry())?;
    let epoch = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(io::Error::other)?
        .as_nanos();
    let mut next_game = 0;
    let mut next_peer = 2;
    let mut events = Events::with_capacity(256);

    loop {
        match poll.poll(&mut events, lobby.poll_timeout(workers.poll_timeout())) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        }
        workers.collect_finished(|names, outcome| lobby.record_match(names, outcome));
        for event in &events {
            let token = event.token();
            if token == MATCH_FINISHED {
                continue;
            }
            if token == LISTENER {
                loop {
                    match listener.accept() {
                        Ok((socket, _)) => {
                            let token = Token(next_peer);
                            next_peer += 1;
                            if let Ok(mut connection) = Connection::new(socket) {
                                if connection.register(poll.registry(), token).is_ok() {
                                    lobby.peers.insert(token, Peer { connection });
                                }
                            }
                        }
                        Err(error) if error.kind() == io::ErrorKind::WouldBlock => break,
                        Err(error)
                            if error.kind() == io::ErrorKind::Interrupted
                                || error.kind() == io::ErrorKind::ConnectionAborted =>
                        {
                            continue;
                        }
                        Err(error) => return Err(error),
                    }
                }
                continue;
            }
            let Some(mut peer) = lobby.peers.remove(&token) else {
                continue;
            };
            let lines = if event.is_readable() || event.is_read_closed() || event.is_error() {
                peer.connection.read_lines()
            } else {
                Ok(Vec::new())
            };
            if let Ok(lines) = lines {
                for line in lines {
                    lobby.command(token, &mut peer, &line);
                    if peer.connection.pending_bytes() > 1024 * 1024 {
                        break;
                    }
                }
                if peer.connection.pending_bytes() <= 1024 * 1024
                    && peer.connection.flush(poll.registry(), token).is_ok()
                {
                    lobby.peers.insert(token, peer);
                    continue;
                }
            }
            if let Some(ticket) = lobby.waiting.cancel(token) {
                lobby.busy.remove(&ticket.name);
                if let Some((_, log)) = &mut lobby.match_log {
                    log.cancelled(lobby.policy, &ticket);
                }
            }
        }

        let now = Instant::now();
        for [first_ticket, second_ticket] in lobby.waiting.take_pairs(now) {
            let first = match lobby.detach(&first_ticket, poll.registry()) {
                Ok(peer) => peer,
                Err(_) => {
                    lobby.waiting.restore(second_ticket, now);
                    continue;
                }
            };
            let second = match lobby.detach(&second_ticket, poll.registry()) {
                Ok(peer) => peer,
                Err(_) => {
                    lobby.restore_peer(first_ticket, first, poll.registry(), now);
                    continue;
                }
            };
            let id = format!("{epoch}-{next_game}");
            next_game += 1;
            let files = options.files(&id);
            let info = MatchInfo::new(id, [first_ticket, second_ticket], now);
            if let Err(error) =
                workers.start_match([first.connection, second.connection], &info, files)
            {
                eprintln!("could not start match: {error}");
                lobby.record_match(&info, None);
            }
        }
        if let Some((file, log)) = &mut lobby.match_log {
            if log.ready() {
                file.write_all(log.bytes())?;
                log.clear();
            }
        }
    }
}
