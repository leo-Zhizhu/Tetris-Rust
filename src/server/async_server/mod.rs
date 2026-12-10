use std::{
    collections::{HashMap, HashSet},
    future, io,
    net::SocketAddr,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::{Instant, SystemTime, UNIX_EPOCH},
};

use tokio::{io::AsyncWriteExt, net::TcpListener, sync::mpsc};

use super::{
    leaderboard::Leaderboard,
    match_state::MatchEnd,
    matchmaking::{Matchmaker, MatchmakingPolicy},
    metrics::{self, MatchInfo, MatchLog, ServerOptions},
};
use crate::{
    game::resources::Resources,
    network::messages::{self, ERR, LobbyCommand, OK, QUEUING},
};

mod connection;
mod session;

use connection::{Input, Peer, run_connection};
use session::run_match;

enum Event {
    Line(usize, String),
    Disconnected(usize),
    Completed(MatchInfo, MatchEnd),
}

async fn wait_for_matchmaking(deadline: Option<Instant>) {
    match deadline {
        Some(deadline) => tokio::time::sleep_until(deadline.into()).await,
        None => future::pending().await,
    }
}

pub async fn run_async(
    address: SocketAddr,
    resources: Resources,
    trace_dir: PathBuf,
    max_ticks: usize,
) -> io::Result<()> {
    run_async_with_matchmaking(
        address,
        resources,
        trace_dir,
        max_ticks,
        MatchmakingPolicy::Fifo,
    )
    .await
}

pub async fn run_async_with_matchmaking(
    address: SocketAddr,
    resources: Resources,
    trace_dir: PathBuf,
    max_ticks: usize,
    policy: MatchmakingPolicy,
) -> io::Result<()> {
    run_async_with_options(
        address,
        resources,
        ServerOptions::new(trace_dir, max_ticks, policy),
    )
    .await
}

pub async fn run_async_with_options(
    address: SocketAddr,
    resources: Resources,
    options: ServerOptions,
) -> io::Result<()> {
    tokio::fs::create_dir_all(&options.trace_dir).await?;
    if let Some(path) = &options.tick_stats {
        tokio::fs::create_dir_all(path).await?;
    }
    let mut match_log = if let Some(path) = &options.match_stats {
        if let Some(parent) = metrics::parent(path) {
            tokio::fs::create_dir_all(parent).await?;
        }
        Some((tokio::fs::File::create(path).await?, MatchLog::default()))
    } else {
        None
    };
    let policy = options.matchmaking;
    let board =
        tokio::task::spawn_blocking(|| Leaderboard::load(PathBuf::from("leaderboard.json")))
            .await??;
    let board = Arc::new(board);
    let listener = TcpListener::bind(address).await?;
    let resources = Arc::new(resources);
    let (events, mut receiver) = mpsc::channel(256);
    let mut peers: HashMap<usize, Peer> = HashMap::new();
    let mut waiting = Matchmaker::new(policy);
    let mut busy = HashSet::new();
    let epoch = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(io::Error::other)?
        .as_nanos();
    let mut next_peer = 0;
    let mut next_game = 0;

    loop {
        let deadline = waiting
            .next_check()
            .into_iter()
            .chain(match_log.as_ref().and_then(|(_, log)| log.deadline()))
            .min();
        tokio::select! {
            _ = wait_for_matchmaking(deadline) => {}
            accepted = listener.accept() => {
                let socket = match accepted {
                    Ok((socket, _)) => socket,
                    Err(error) if error.kind() == io::ErrorKind::ConnectionAborted
                        || error.kind() == io::ErrorKind::Interrupted => continue,
                    Err(error) => return Err(error),
                };
                if socket.set_nodelay(true).is_err() {
                    continue;
                }
                let id = next_peer;
                next_peer += 1;
                let (output, receive) = mpsc::channel(128);
                let input = Arc::new(Mutex::new(Input::default()));
                peers.insert(id, Peer { output, input: Arc::clone(&input) });
                tokio::spawn(run_connection(socket, id, input, receive, events.clone()));
            }
            Some(event) = receiver.recv() => {
                match event {
                    Event::Disconnected(id) => {
                        peers.remove(&id);
                        if let Some(ticket) = waiting.cancel(id) {
                            busy.remove(&ticket.name);
                            if let Some((_, log)) = &mut match_log { log.cancelled(policy, &ticket); }
                        }
                    }
                    Event::Completed(info, outcome) => {
                        let records = Arc::clone(&board);
                        let match_info = info.clone();
                        tokio::task::spawn_blocking(move || {
                            records.record_result(&match_info, outcome.outcome);
                        }).await?;
                        for name in info.players() { busy.remove(name); }
                        if let Some((_, log)) = &mut match_log { log.finished(policy, &info, Some(outcome)); }
                    }
                    Event::Line(id, line) => {
                        let Some(peer) = peers.get(&id) else { continue };
                        let response = match messages::parse_lobby_command(&line) {
                            Some(LobbyCommand::Register(name)) => {
                                let records = Arc::clone(&board);
                                let name = name.to_owned();
                                if tokio::task::spawn_blocking(move || records.register(&name)).await?.is_ok() {
                                    format!("{OK}\n")
                                } else {
                                    format!("{ERR}\n")
                                }
                            }
                            Some(LobbyCommand::Leaderboard) => board.response(),
                            Some(LobbyCommand::Matchmake(name))
                                if !waiting.contains(id) && !busy.contains(name) =>
                            {
                                if let Some(elo) = board.elo(name) {
                                    busy.insert(name.to_owned());
                                    waiting.enqueue(id, name.to_owned(), elo, Instant::now());
                                    format!("{QUEUING}\n")
                                } else {
                                    format!("{ERR}\n")
                                }
                            }
                            _ => format!("{ERR}\n"),
                        };
                        peer.line(response);
                    }
                }
            }
        }
        if let Some((file, log)) = &mut match_log {
            if log.ready() {
                file.write_all(log.bytes()).await?;
                file.flush().await?;
                log.clear();
            }
        }
        let now = Instant::now();
        if !waiting.next_check().is_some_and(|deadline| now >= deadline) {
            continue;
        }
        waiting.remove_if(|ticket| {
            if peers[&ticket.peer].input.lock().unwrap().disconnected {
                busy.remove(&ticket.name);
                if let Some((_, log)) = &mut match_log {
                    log.cancelled(policy, ticket);
                }
                true
            } else {
                false
            }
        });
        for [first, second] in waiting.take_pairs(now) {
            let players = [
                peers.remove(&first.peer).unwrap(),
                peers.remove(&second.peer).unwrap(),
            ];
            for peer in &players {
                peer.input.lock().unwrap().playing = true;
            }
            let id = format!("{epoch}-{next_game}");
            let files = options.files(&id);
            let info = MatchInfo::new(id, [first, second], now);
            next_game += 1;
            tokio::spawn(run_match(
                players,
                info,
                Arc::clone(&resources),
                files,
                options.max_ticks,
                events.clone(),
            ));
        }
    }
}
