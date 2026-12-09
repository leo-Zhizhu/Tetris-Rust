mod asynchronous;
mod connection;
mod process;

pub use asynchronous::run_async;
pub use process::run_worker;
mod leaderboard;
mod session;

use std::{
    collections::{HashMap, HashSet, VecDeque},
    fs, io,
    net::SocketAddr,
    path::PathBuf,
    sync::{Arc, mpsc},
    thread,
    time::{SystemTime, UNIX_EPOCH},
};

use mio::{Events, Interest, Poll, Token, Waker, net::TcpListener};

use crate::{protocol::valid_username, resources::Resources};

use connection::Connection;
use leaderboard::Leaderboard;
use session::{Outcome, Session};

const LISTENER: Token = Token(0);
const MATCH_FINISHED: Token = Token(1);

struct Peer {
    connection: Connection,
    queued_name: Option<String>,
}

struct Completed {
    names: [String; 2],
    outcome: Option<Outcome>,
    saved: mpsc::Sender<()>,
}

struct Lobby {
    peers: HashMap<Token, Peer>,
    waiting: VecDeque<Token>,
    busy: HashSet<String>,
    board: Leaderboard,
    leaderboard_path: PathBuf,
}

impl Lobby {
    fn command(&mut self, token: Token, peer: &mut Peer, line: &str) {
        let mut fields = line.split_ascii_whitespace();
        let command = fields.next();
        let name = fields.next();
        let extra = fields.next().is_some();
        let reply = match (command, name, extra) {
            (Some("REGISTER"), Some(name), false) if valid_username(name) => {
                if leaderboard::register(&mut self.board, &self.leaderboard_path, name).is_ok() {
                    "OK\n"
                } else {
                    "ERR\n"
                }
            }
            (Some("LEADERBOARD"), None, false) => {
                peer.connection.queue(&leaderboard::response(&self.board));
                return;
            }
            (Some("MATCHMAKE"), Some(name), false)
                if peer.queued_name.is_none()
                    && self.board.contains_key(name)
                    && self.busy.insert(name.to_owned()) =>
            {
                peer.queued_name = Some(name.to_owned());
                self.waiting.push_back(token);
                "QUEUING\n"
            }
            _ => "ERR\n",
        };
        peer.connection.queue(reply);
    }

    fn finish_match(&mut self, completed: Completed) {
        if let Some(outcome) = completed.outcome {
            leaderboard::record_result(&mut self.board, &completed.names, outcome);
            if let Err(error) = leaderboard::save(&self.leaderboard_path, &self.board) {
                eprintln!("could not save leaderboard: {error}");
            }
        }
        for name in &completed.names {
            self.busy.remove(name);
        }
        let _ = completed.saved.send(());
    }

    fn take_waiting(&mut self, registry: &mio::Registry) -> io::Result<(String, Connection)> {
        let token = self.waiting.pop_front().unwrap();
        let mut peer = self.peers.remove(&token).unwrap();
        let name = peer.queued_name.take().unwrap();
        if let Err(error) = peer.connection.deregister(registry) {
            self.busy.remove(&name);
            return Err(error);
        }
        Ok((name, peer.connection))
    }
}

pub fn run_threads(
    address: SocketAddr,
    resources: Resources,
    trace_dir: PathBuf,
    max_ticks: usize,
) -> io::Result<()> {
    run_lobby(address, resources, trace_dir, max_ticks, None)
}

pub fn run_processes(
    address: SocketAddr,
    resource_dir: PathBuf,
    trace_dir: PathBuf,
    max_ticks: usize,
) -> io::Result<()> {
    let resources = Resources::load(&resource_dir);
    run_lobby(address, resources, trace_dir, max_ticks, Some(resource_dir))
}

fn run_lobby(
    address: SocketAddr,
    resources: Resources,
    trace_dir: PathBuf,
    max_ticks: usize,
    process_resources: Option<PathBuf>,
) -> io::Result<()> {
    let mut workers = process::Workers::default();
    let timeout = process_resources
        .as_ref()
        .map(|_| std::time::Duration::from_millis(20));
    fs::create_dir_all(&trace_dir)?;
    let leaderboard_path = PathBuf::from("leaderboard.json");
    let mut lobby = Lobby {
        peers: HashMap::new(),
        waiting: VecDeque::new(),
        busy: HashSet::new(),
        board: leaderboard::load(&leaderboard_path)?,
        leaderboard_path,
    };
    let mut listener = TcpListener::bind(address)?;
    let mut poll = Poll::new()?;
    poll.registry()
        .register(&mut listener, LISTENER, Interest::READABLE)?;
    let waker = Arc::new(Waker::new(poll.registry(), MATCH_FINISHED)?);
    let (send_result, results) = mpsc::channel();
    let resources = Arc::new(resources);
    let epoch = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(io::Error::other)?
        .as_nanos();
    let mut next_game = 0;
    let mut next_peer = 2;
    let mut events = Events::with_capacity(256);

    loop {
        match poll.poll(&mut events, timeout) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        }
        workers.collect(&mut lobby);
        for result in results.try_iter() {
            lobby.finish_match(result);
        }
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
                                    lobby.peers.insert(
                                        token,
                                        Peer {
                                            connection,
                                            queued_name: None,
                                        },
                                    );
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
            if let Some(name) = peer.queued_name {
                lobby.busy.remove(&name);
                lobby.waiting.retain(|&waiting| waiting != token);
            }
        }

        while lobby.waiting.len() >= 2 {
            let (first, first_socket) = match lobby.take_waiting(poll.registry()) {
                Ok(peer) => peer,
                Err(_) => continue,
            };
            let (second, second_socket) = match lobby.take_waiting(poll.registry()) {
                Ok(peer) => peer,
                Err(_) => {
                    lobby.busy.remove(&first);
                    continue;
                }
            };
            let names = [first, second];
            let trace_path = trace_dir.join(format!("{epoch}-{next_game}.txt"));
            next_game += 1;
            if let Some(directory) = &process_resources {
                if let Err(error) = workers.spawn(
                    [first_socket, second_socket],
                    names.clone(),
                    directory.clone(),
                    trace_path,
                    max_ticks,
                ) {
                    eprintln!("could not start match: {error}");
                    for name in &names {
                        lobby.busy.remove(name);
                    }
                }
                continue;
            }
            let resources = Arc::clone(&resources);
            let waker = Arc::clone(&waker);
            let send_result = send_result.clone();
            let players = names.clone();
            let started = thread::Builder::new().spawn(move || {
                let finished = Session::new(first_socket, second_socket).and_then(|mut session| {
                    let outcome = session.play(&resources, max_ticks, &trace_path)?;
                    Ok((session, outcome))
                });
                let outcome = match &finished {
                    Ok((_, outcome)) => Some(*outcome),
                    Err(error) => {
                        eprintln!("match failed: {error}");
                        None
                    }
                };
                let (saved, confirmation) = mpsc::channel();
                if send_result
                    .send(Completed {
                        names: players,
                        outcome,
                        saved,
                    })
                    .is_ok()
                    && waker.wake().is_ok()
                    && confirmation.recv().is_ok()
                {
                    if let Ok((mut session, outcome)) = finished {
                        let _ = session.finish(outcome);
                    }
                }
            });
            if let Err(error) = started {
                eprintln!("could not start match: {error}");
                for name in &names {
                    lobby.busy.remove(name);
                }
            }
        }
    }
}
