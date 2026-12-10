use std::{
    collections::{HashMap, HashSet, VecDeque},
    io,
    net::SocketAddr,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
    sync::{mpsc, oneshot},
    time::{Instant, sleep_until, timeout},
};

use super::{
    game::{Match, Outcome, outcome_for_missing},
    leaderboard::{self, Leaderboard, Record},
    lines::Lines,
};
use crate::{
    bot::TetrisAction,
    game::resources::Resources,
    network::{
        TICK_INTERVAL,
        messages::{self, ERR, LobbyCommand, OK, QUEUING},
    },
};

#[derive(Default)]
struct Input {
    playing: bool,
    disconnected: bool,
    slot: Option<TetrisAction>,
}

enum Output {
    Line(String),
    Finish(String),
}

#[derive(Clone)]
struct Peer {
    output: mpsc::Sender<Output>,
    input: Arc<Mutex<Input>>,
}

impl Peer {
    fn send(&self, message: Output) {
        if self.output.try_send(message).is_err() {
            self.input.lock().unwrap().disconnected = true;
        }
    }

    fn line(&self, message: String) {
        self.send(Output::Line(message));
    }
}

enum Event {
    Line(usize, String),
    Disconnected(usize),
    Completed {
        names: [String; 2],
        outcome: Outcome,
        saved: oneshot::Sender<()>,
    },
}

async fn connection(
    socket: tokio::net::TcpStream,
    id: usize,
    input: Arc<Mutex<Input>>,
    mut output: mpsc::Receiver<Output>,
    events: mpsc::Sender<Event>,
) {
    let (mut reader, mut writer) = socket.into_split();
    let read = async {
        let mut decoder = Lines::default();
        let mut buffer = [0; 4096];
        let mut lines = Vec::new();
        loop {
            let count = reader.read(&mut buffer).await?;
            if count == 0 {
                return Ok::<(), io::Error>(());
            }
            decoder.read(&buffer[..count], &mut lines);
            for text in lines.drain(..) {
                let playing = {
                    let mut state = input.lock().unwrap();
                    if state.playing && state.slot.is_none() {
                        state.slot = messages::parse_input(&text);
                    }
                    state.playing
                };
                if !playing && events.send(Event::Line(id, text)).await.is_err() {
                    return Ok(());
                }
            }
        }
    };
    let write = async {
        while let Some(message) = output.recv().await {
            let (line, finished) = match message {
                Output::Line(line) => (line, false),
                Output::Finish(line) => (line, true),
            };
            timeout(Duration::from_secs(1), writer.write_all(line.as_bytes())).await??;
            if finished {
                writer.shutdown().await?;
                tokio::time::sleep(Duration::from_secs(1)).await;
                break;
            }
        }
        Ok::<(), io::Error>(())
    };
    tokio::select! {
        _ = read => {}
        _ = write => {}
    }
    input.lock().unwrap().disconnected = true;
    let _ = events.send(Event::Disconnected(id)).await;
}

async fn save(path: &Path, board: &Leaderboard) -> io::Result<()> {
    let temp = path.with_extension("tmp");
    tokio::fs::write(&temp, serde_json::to_vec(board)?).await?;
    tokio::fs::rename(temp, path).await
}

async fn game(
    peers: [Peer; 2],
    names: [String; 2],
    resources: Arc<Resources>,
    trace: PathBuf,
    max_ticks: usize,
    events: mpsc::Sender<Event>,
) {
    let mut game = Match::new(&resources, max_ticks);
    for (player, peer) in peers.iter().enumerate() {
        peer.line(game.start_message(player));
    }
    let mut deadline = Instant::now() + TICK_INTERVAL;
    let outcome = loop {
        sleep_until(deadline).await;
        let mut applied = [TetrisAction::E; 2];
        let mut disconnected = [false; 2];
        for player in 0..2 {
            let mut input = peers[player].input.lock().unwrap();
            disconnected[player] = input.disconnected;
            applied[player] = input.slot.take().unwrap_or(TetrisAction::E);
        }
        if let Some(outcome) = outcome_for_missing(disconnected) {
            break outcome;
        }
        let (frame, outcome) = game.step(applied);
        for peer in &peers {
            peer.line(frame.clone());
        }
        if let Some(outcome) = outcome {
            break outcome;
        }
        deadline += TICK_INTERVAL;
        tokio::task::yield_now().await;
    };
    if let Err(error) = tokio::fs::write(trace, game.trace()).await {
        eprintln!("could not write game trace: {error}");
    }
    let (saved, confirmation) = oneshot::channel();
    if events
        .send(Event::Completed {
            names,
            outcome,
            saved,
        })
        .await
        .is_err()
        || confirmation.await.is_err()
    {
        return;
    }
    for (player, peer) in peers.iter().enumerate() {
        peer.send(Output::Finish(outcome.message(player)));
    }
}

pub async fn run_async(
    address: SocketAddr,
    resources: Resources,
    trace_dir: PathBuf,
    max_ticks: usize,
) -> io::Result<()> {
    tokio::fs::create_dir_all(&trace_dir).await?;
    let path = PathBuf::from("leaderboard.json");
    let mut board: Leaderboard = match tokio::fs::read(&path).await {
        Ok(bytes) => serde_json::from_slice(&bytes)?,
        Err(error) if error.kind() == io::ErrorKind::NotFound => HashMap::new(),
        Err(error) => return Err(error),
    };
    let listener = TcpListener::bind(address).await?;
    let resources = Arc::new(resources);
    let (events, mut receiver) = mpsc::channel(256);
    let mut peers: HashMap<usize, Peer> = HashMap::new();
    let mut waiting: VecDeque<(usize, String)> = VecDeque::new();
    let mut busy = HashSet::new();
    let epoch = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(io::Error::other)?
        .as_nanos();
    let mut next_peer = 0;
    let mut next_game = 0;

    loop {
        tokio::select! {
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
                tokio::spawn(connection(socket, id, input, receive, events.clone()));
            }
            Some(event) = receiver.recv() => {
                match event {
                    Event::Disconnected(id) => {
                        peers.remove(&id);
                        waiting.retain(|(queued, name)| {
                            if *queued == id { busy.remove(name); false } else { true }
                        });
                    }
                    Event::Completed { names, outcome, saved } => {
                        leaderboard::record_result(&mut board, &names, outcome);
                        if let Err(error) = save(&path, &board).await {
                            eprintln!("could not save leaderboard: {error}");
                        }
                        for name in &names { busy.remove(name); }
                        let _ = saved.send(());
                    }
                    Event::Line(id, line) => {
                        let Some(peer) = peers.get(&id) else { continue };
                        let response = match messages::parse_lobby_command(&line) {
                            Some(LobbyCommand::Register(name)) if !board.contains_key(name) =>
                            {
                                board.insert(name.to_owned(), Record::new());
                                if save(&path, &board).await.is_ok() {
                                    format!("{OK}\n")
                                } else {
                                    board.remove(name);
                                    format!("{ERR}\n")
                                }
                            }
                            Some(LobbyCommand::Leaderboard) => leaderboard::response(&board),
                            Some(LobbyCommand::Matchmake(name))
                                if !waiting.iter().any(|(queued, _)| *queued == id)
                                    && board.contains_key(name)
                                    && busy.insert(name.to_owned()) =>
                            {
                                waiting.push_back((id, name.to_owned()));
                                format!("{QUEUING}\n")
                            }
                            _ => format!("{ERR}\n"),
                        };
                        peer.line(response);
                    }
                }
            }
        }
        waiting.retain(|(id, name)| {
            if peers[id].input.lock().unwrap().disconnected {
                busy.remove(name);
                false
            } else {
                true
            }
        });
        while waiting.len() >= 2 {
            let (first, first_name) = waiting.pop_front().unwrap();
            let (second, second_name) = waiting.pop_front().unwrap();
            let players = [
                peers.remove(&first).unwrap(),
                peers.remove(&second).unwrap(),
            ];
            for peer in &players {
                peer.input.lock().unwrap().playing = true;
            }
            let trace = trace_dir.join(format!("{epoch}-{next_game}.txt"));
            next_game += 1;
            tokio::spawn(game(
                players,
                [first_name, second_name],
                Arc::clone(&resources),
                trace,
                max_ticks,
                events.clone(),
            ));
        }
    }
}
