use std::{
    collections::{HashMap, HashSet, VecDeque},
    io,
    net::SocketAddr,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use tokio::{
    io::{AsyncReadExt, AsyncWriteExt, BufReader},
    net::TcpListener,
    sync::{mpsc, oneshot},
    time::{Instant, sleep_until, timeout},
};

use super::{
    leaderboard::{self, Leaderboard, Record},
    session::Outcome,
};
use crate::{bot::TetrisAction, multiplayer::MultiplayerGame, protocol, resources::Resources};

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
    let (reader, mut writer) = socket.into_split();
    let mut reader = BufReader::new(reader);
    let read = async {
        let mut line = Vec::new();
        let mut discard = false;
        loop {
            let byte = reader.read_u8().await?;
            if byte != b'\n' {
                if !discard {
                    if !byte.is_ascii() || line.len() == 256 {
                        line.clear();
                        discard = true;
                    } else {
                        line.push(byte);
                    }
                }
                continue;
            }
            let text = String::from_utf8(std::mem::take(&mut line)).unwrap();
            discard = false;
            let playing = {
                let mut state = input.lock().unwrap();
                if state.playing && state.slot.is_none() {
                    let mut fields = text.split_ascii_whitespace();
                    if fields.next() == Some("INPUT") {
                        let action = protocol::parse_action(fields.next());
                        if fields.next().is_none() {
                            state.slot = action.ok();
                        }
                    }
                }
                state.playing
            };
            if !playing && events.send(Event::Line(id, text)).await.is_err() {
                return Ok::<(), io::Error>(());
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
    let seed = u128::from_le_bytes(resources.config.random_seed);
    for (player, peer) in peers.iter().enumerate() {
        peer.line(format!("GAME_START {player} {seed}\n"));
    }
    let mut game = MultiplayerGame::new([(*resources).clone(), (*resources).clone()]);
    let mut actions = [String::new(), String::new()];
    let interval = Duration::from_secs_f64(1.0 / 60.0);
    let mut deadline = Instant::now() + interval;
    let mut tick = 0;
    let outcome = loop {
        sleep_until(deadline).await;
        let mut applied = [TetrisAction::E; 2];
        let mut disconnected = [false; 2];
        for player in 0..2 {
            let mut input = peers[player].input.lock().unwrap();
            disconnected[player] = input.disconnected;
            applied[player] = input.slot.take().unwrap_or(TetrisAction::E);
        }
        match disconnected {
            [true, true] => break Outcome::Draw,
            [true, false] => break Outcome::Winner(1),
            [false, true] => break Outcome::Winner(0),
            _ => {}
        }
        game.step([applied[0].into(), applied[1].into()]);
        let [first, second] = applied.map(|action| action as u8 as char);
        actions[0].push(first);
        actions[1].push(second);
        let frame = format!("FRAME {tick} {first} {second}\n");
        for peer in &peers {
            peer.line(frame.clone());
        }
        tick += 1;
        if tick == max_ticks {
            break Outcome::Draw;
        }
        match (game.games()[0].is_over(), game.games()[1].is_over()) {
            (true, true) => break Outcome::Draw,
            (true, false) => break Outcome::Winner(1),
            (false, true) => break Outcome::Winner(0),
            _ => {}
        }
        deadline += interval;
        tokio::task::yield_now().await;
    };
    if let Err(error) = tokio::fs::write(trace, format!("{}\n{}\n", actions[0], actions[1])).await {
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
        let result = match outcome {
            Outcome::Winner(winner) if winner == player => "WIN",
            Outcome::Winner(_) => "LOSS",
            Outcome::Draw => "DRAW",
        };
        peer.send(Output::Finish(format!("GAMEOVER {result}\n")));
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
                let (socket, _) = accepted?;
                socket.set_nodelay(true)?;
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
                        let mut fields = line.split_ascii_whitespace();
                        let command = fields.next();
                        let name = fields.next();
                        let extra = fields.next().is_some();
                        let response = match (command, name, extra) {
                            (Some("REGISTER"), Some(name), false)
                                if protocol::valid_username(name) && !board.contains_key(name) =>
                            {
                                board.insert(name.to_owned(), Record::new());
                                if save(&path, &board).await.is_ok() {
                                    "OK\n".into()
                                } else {
                                    board.remove(name);
                                    "ERR\n".into()
                                }
                            }
                            (Some("LEADERBOARD"), None, false) => leaderboard::response(&board),
                            (Some("MATCHMAKE"), Some(name), false)
                                if !waiting.iter().any(|(queued, _)| *queued == id)
                                    && board.contains_key(name)
                                    && busy.insert(name.to_owned()) =>
                            {
                                waiting.push_back((id, name.to_owned()));
                                "QUEUING\n".into()
                            }
                            _ => "ERR\n".into(),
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
