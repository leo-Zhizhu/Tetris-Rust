use std::{
    fs,
    io::{BufRead, BufReader, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::atomic::{AtomicUsize, Ordering},
    thread,
    time::{Duration, Instant},
};

use p5_tetris::{input::parse_actions, multiplayer::MultiplayerGame, resources::Resources};

const MODES: &[(&str, Option<&str>)] = &[
    ("threads", None),
    ("multi-process", None),
    ("multi-process", Some("pipe")),
    ("multi-process", Some("socket")),
    ("async", None),
];

struct Server {
    child: Child,
    directory: PathBuf,
    address: SocketAddr,
    mode: &'static str,
    ipc: Option<&'static str>,
    max_ticks: usize,
    matchmaking: &'static str,
}

impl Server {
    fn start(mode: &'static str, ipc: Option<&'static str>, max_ticks: usize) -> Self {
        Self::start_with_matchmaking(mode, ipc, max_ticks, "fifo", None)
    }

    fn start_with_matchmaking(
        mode: &'static str,
        ipc: Option<&'static str>,
        max_ticks: usize,
        matchmaking: &'static str,
        leaderboard: Option<&str>,
    ) -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let directory = std::env::temp_dir().join(format!(
            "p6-server-test-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed),
        ));
        fs::create_dir_all(&directory).unwrap();
        if let Some(leaderboard) = leaderboard {
            fs::write(directory.join("leaderboard.json"), leaderboard).unwrap();
        }
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        drop(listener);
        let child = Self::spawn(&directory, address, mode, ipc, max_ticks, matchmaking);
        Self {
            child,
            directory,
            address,
            mode,
            ipc,
            max_ticks,
            matchmaking,
        }
    }

    fn spawn(
        directory: &Path,
        address: SocketAddr,
        mode: &str,
        ipc: Option<&str>,
        max_ticks: usize,
        matchmaking: &str,
    ) -> Child {
        let mut command = Command::new(env!("CARGO_BIN_EXE_tetris-server"));
        if let Some(ipc) = ipc {
            command.args(["--ipc", ipc]);
        }
        if matchmaking != "fifo" {
            command.args(["--matchmaking", matchmaking]);
        }
        let errors = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(directory.join("server.log"))
            .unwrap();
        command
            .current_dir(directory)
            .stderr(Stdio::from(errors))
            .args(["--mode", mode, "--port", &address.port().to_string()])
            .arg("--resources")
            .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("resources"))
            .args([
                "--max-game-ticks",
                &max_ticks.to_string(),
                "--trace-dir",
                "traces",
                "--tick-stats",
                "ticks",
                "--match-stats",
                "matches.jsonl",
            ])
            .spawn()
            .unwrap()
    }

    fn restart(&mut self) {
        self.child.kill().unwrap();
        self.child.wait().unwrap();
        self.child = Self::spawn(
            &self.directory,
            self.address,
            self.mode,
            self.ipc,
            self.max_ticks,
            self.matchmaking,
        );
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = fs::remove_dir_all(&self.directory);
    }
}

fn connect(address: SocketAddr) -> BufReader<TcpStream> {
    for _ in 0..100 {
        if let Ok(socket) = TcpStream::connect(address) {
            socket
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            socket.set_nodelay(true).unwrap();
            return BufReader::new(socket);
        }
        thread::sleep(Duration::from_millis(10));
    }
    panic!("server did not start");
}

fn send(socket: &mut BufReader<TcpStream>, message: &str) {
    socket.get_mut().write_all(message.as_bytes()).unwrap();
}

fn line(socket: &mut BufReader<TcpStream>) -> String {
    let mut line = String::new();
    assert_ne!(socket.read_line(&mut line).unwrap(), 0);
    line.trim_end_matches('\n').to_owned()
}

fn register(address: SocketAddr, name: &str) -> BufReader<TcpStream> {
    let mut peer = connect(address);
    send(&mut peer, &format!("REGISTER {name}\n"));
    assert_eq!(line(&mut peer), "OK");
    peer
}

fn queue(peer: &mut BufReader<TcpStream>, name: &str) {
    send(peer, &format!("MATCHMAKE {name}\n"));
    assert_eq!(line(peer), "QUEUING");
}

fn result(peer: &mut BufReader<TcpStream>) -> String {
    loop {
        let message = line(peer);
        if !message.starts_with("FRAME ") {
            return message;
        }
    }
}

fn wait_for<T>(message: &str, mut check: impl FnMut() -> Option<T>) -> T {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if let Some(value) = check() {
            return value;
        }
        assert!(Instant::now() < deadline, "{message}");
        thread::sleep(Duration::from_millis(10));
    }
}

fn saved_board(server: &Server) -> serde_json::Value {
    let bytes = fs::read(server.directory.join("leaderboard.json")).unwrap();
    serde_json::from_slice(&bytes).unwrap()
}

fn finished_traces(server: &Server, count: usize) -> Vec<(PathBuf, String)> {
    wait_for("game traces missing", || {
        let mut traces = Vec::new();
        for entry in fs::read_dir(server.directory.join("traces")).unwrap() {
            let path = entry.unwrap().path();
            let trace = fs::read_to_string(&path).unwrap();
            if trace.ends_with('\n') && trace.lines().count() == 2 {
                traces.push((path, trace));
            }
        }
        (traces.len() == count).then_some(traces)
    })
}

#[test]
fn gameover_is_sent_while_the_save_is_blocked() {
    for &(mode, ipc) in MODES {
        let server = Server::start(mode, ipc, 2);
        let mut alice = register(server.address, "alice");
        let mut bob = register(server.address, "bob");
        assert!(
            Command::new("mkfifo")
                .arg(server.directory.join("leaderboard.tmp"))
                .status()
                .unwrap()
                .success()
        );
        queue(&mut alice, "alice");
        queue(&mut bob, "bob");
        assert!(line(&mut alice).starts_with("GAME_START 0 "));
        assert!(line(&mut bob).starts_with("GAME_START 1 "));
        assert_eq!(result(&mut alice), "GAMEOVER DRAW");
        assert_eq!(result(&mut bob), "GAMEOVER DRAW");
        assert_eq!(saved_board(&server)["alice"]["draws"], 0);
    }
}

#[test]
fn failed_save_rolls_back_both_records() {
    let original = r#"{"alice":{"elo":1000,"wins":3,"losses":2,"draws":1},
                       "bob":{"elo":1160,"wins":5,"losses":2,"draws":4}}"#;
    for &(mode, ipc) in MODES {
        let mut server = Server::start_with_matchmaking(mode, ipc, 2, "fifo", Some(original));
        fs::create_dir(server.directory.join("leaderboard.tmp")).unwrap();
        let mut alice = connect(server.address);
        let mut bob = connect(server.address);
        queue(&mut alice, "alice");
        queue(&mut bob, "bob");
        assert!(line(&mut alice).starts_with("GAME_START 0 "));
        assert!(line(&mut bob).starts_with("GAME_START 1 "));
        assert_eq!(result(&mut alice), "GAMEOVER DRAW");
        assert_eq!(result(&mut bob), "GAMEOVER DRAW");
        wait_for("leaderboard error not logged", || {
            let log = fs::read_to_string(server.directory.join("server.log")).unwrap();
            log.lines()
                .any(|line| {
                    line.contains("leaderboard save failed") && line.contains("alice vs bob")
                })
                .then_some(())
        });
        assert_eq!(
            saved_board(&server),
            serde_json::from_str::<serde_json::Value>(original).unwrap()
        );
        for attempt in 0..2 {
            if attempt == 1 {
                server.restart();
            }
            let mut observer = connect(server.address);
            send(&mut observer, "LEADERBOARD\n");
            assert_eq!(line(&mut observer), "LEADERBOARD 2");
            assert_eq!(line(&mut observer), "1 1160 5 2 4");
            assert_eq!(line(&mut observer), "2 1000 3 2 1");
        }
    }
}

#[test]
fn load_generator_records_games_and_numbered_clients() {
    let server = Server::start("async", None, 6);
    drop(connect(server.address));
    let load = server.directory.join("load");
    let mut child = Command::new(env!("CARGO_BIN_EXE_load-generator"))
        .args([
            "12",
            "--server",
            &server.address.to_string(),
            "--namespace",
            "smoke",
            "--duration-secs",
            "3",
            "--ramp-secs",
            "0.1",
            "--rest-secs",
            "0.05",
            "--heavy-limit",
            "2",
        ])
        .arg("--out")
        .arg(&load)
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        if let Some(status) = child.try_wait().unwrap() {
            assert!(status.success());
            break;
        }
        if Instant::now() >= deadline {
            child.kill().unwrap();
            child.wait().unwrap();
            panic!("load generator did not stop");
        }
        thread::sleep(Duration::from_millis(20));
    }
    let activity = fs::read_to_string(load.join("activity.jsonl")).unwrap();
    let last: serde_json::Value = serde_json::from_str(activity.lines().last().unwrap()).unwrap();
    let bots = last["bot_types"].as_array().unwrap();
    assert_eq!(bots.len(), 11);
    assert!(bots.iter().all(|bot| bot["started"].as_u64().unwrap() > 0));
    let saved = fs::read_to_string(server.directory.join("leaderboard.json")).unwrap();
    let board: serde_json::Value = serde_json::from_str(&saved).unwrap();
    for name in [
        "smoke-0", "smoke-1", "smoke-2", "smoke-3", "smoke-4", "smoke-5", "smoke-6", "smoke-7",
        "smoke-8", "smoke-9", "smoke-10", "smoke-11",
    ] {
        assert!(board[name]["elo"].is_i64());
    }
    let attempts = fs::read_to_string(load.join("attempts.jsonl")).unwrap();
    assert!(attempts.lines().any(|line| {
        let row: serde_json::Value = serde_json::from_str(line).unwrap();
        row["status"] == "completed" && row["wait_us"].is_u64() && row["playing_us"].is_u64()
    }));

    let deadline = Instant::now() + Duration::from_secs(3);
    let game = loop {
        let matches = fs::read_to_string(server.directory.join("matches.jsonl")).unwrap();
        if let Some(row) = matches
            .lines()
            .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
            .find(|row| row["reason"] == "tick_cap")
        {
            break row;
        }
        assert!(
            Instant::now() < deadline,
            "tick-capped match record missing"
        );
        thread::sleep(Duration::from_millis(20));
    };
    let id = game["game"]["game_id"].as_str().unwrap();
    let trace =
        fs::read_to_string(server.directory.join("traces").join(format!("{id}.txt"))).unwrap();
    assert!(trace.lines().all(|row| row.len() == 6));
    let ticks =
        fs::read_to_string(server.directory.join("ticks").join(format!("{id}.txt"))).unwrap();
    assert_eq!(ticks.lines().count(), 5);
    for (index, row) in ticks.lines().enumerate() {
        let values: Vec<i64> = row
            .split_whitespace()
            .map(|field| field.parse().unwrap())
            .collect();
        assert_eq!(values.len(), 3);
        assert_eq!(values[0], index as i64 + 1);
        assert!(values[1] >= 0);
    }
}

#[test]
fn balanced_matches_waiting_clients_without_another_request() {
    let ratings = r#"{"low":{"elo":1000,"wins":0,"losses":0,"draws":0},
                      "high":{"elo":1160,"wins":0,"losses":0,"draws":0}}"#;
    for mode in ["threads", "async"] {
        let server = Server::start_with_matchmaking(mode, None, 1, "balanced", Some(ratings));
        let mut low = connect(server.address);
        let mut high = connect(server.address);
        let queued_at = Instant::now();
        queue(&mut low, "low");
        queue(&mut high, "high");
        assert!(line(&mut low).starts_with("GAME_START 0 "));
        assert!(line(&mut high).starts_with("GAME_START 1 "));
        assert!(queued_at.elapsed() >= Duration::from_secs(2));
        assert_eq!(result(&mut low), "GAMEOVER DRAW");
        assert_eq!(result(&mut high), "GAMEOVER DRAW");
        let board = wait_for("draw rating not saved", || {
            let board = saved_board(&server);
            (board["low"]["elo"] == 1007).then_some(board)
        });
        assert_eq!(board["high"]["elo"], 1153);
    }
}

#[test]
fn match_ticks_without_input_and_records_applied_actions() {
    for &(mode, ipc) in MODES {
        let server = Server::start(mode, ipc, 30);
        let _idle = connect(server.address);
        let mut first = register(server.address, "alice");
        queue(&mut first, "alice");
        send(&mut first, "MATCHMAKE alice\n");
        assert_eq!(line(&mut first), "ERR");
        let mut second = register(server.address, "bob");
        queue(&mut second, "bob");
        let first_start = line(&mut first);
        let second_start = line(&mut second);
        assert_eq!(
            first_start.strip_prefix("GAME_START 0 ").unwrap(),
            second_start.strip_prefix("GAME_START 1 ").unwrap(),
        );
        send(&mut first, "INPUT ?\nINPUT L\nINPUT H\n");
        let mut first_trace = String::new();
        for tick in 0..30 {
            let frame = line(&mut first);
            assert_eq!(frame, line(&mut second), "{mode} {ipc:?}");
            let moves = frame.strip_prefix(&format!("FRAME {tick} ")).unwrap();
            match moves {
                "L E" => first_trace.push('L'),
                "E E" => first_trace.push('E'),
                _ => panic!("{mode}: unexpected frame {frame}"),
            }
        }
        assert_eq!(first_trace.matches('L').count(), 1);
        assert_eq!(line(&mut first), "GAMEOVER DRAW");
        assert_eq!(line(&mut second), "GAMEOVER DRAW");
        let (path, trace) = finished_traces(&server, 1).pop().unwrap();
        assert_eq!(trace, format!("{first_trace}\n{}\n", "E".repeat(30)),);
        let ticks_path = server
            .directory
            .join("ticks")
            .join(path.file_name().unwrap());
        let ticks = wait_for("tick stats missing", || {
            let ticks = fs::read_to_string(&ticks_path).ok()?;
            (ticks.ends_with('\n') && ticks.lines().count() == 29).then_some(ticks)
        });
        let mut elapsed_us = 0;
        for (index, row) in ticks.lines().enumerate() {
            let values: Vec<i64> = row
                .split_whitespace()
                .map(|field| field.parse().unwrap())
                .collect();
            let tick = index as i64 + 1;
            assert_eq!(values.len(), 3);
            assert_eq!(values[0], tick);
            assert!(values[1] >= 0);
            elapsed_us += values[1];
            let expected_lateness = elapsed_us - tick * 16_666_667 / 1_000;
            assert!((values[2] - expected_lateness).abs() <= tick + 1);
        }
    }
}

#[test]
fn concurrent_games_disconnects_and_persistence() {
    for &(mode, ipc) in MODES {
        let mut server = Server::start(mode, ipc, 120);
        let mut first = register(server.address, "alice");
        queue(&mut first, "alice");
        drop(first);
        first = connect(server.address);
        for attempt in 0..100 {
            send(&mut first, "MATCHMAKE alice\n");
            if line(&mut first) == "QUEUING" {
                break;
            }
            assert!(attempt < 99, "{mode}: disconnected bot remained queued");
            thread::sleep(Duration::from_millis(10));
        }
        let mut admin = connect(server.address);
        send(
            &mut admin,
            "UNKNOWN\nREGISTER alice\nMATCHMAKE missing\nMATCHMAKE alice\n",
        );
        for _ in 0..4 {
            assert_eq!(line(&mut admin), "ERR");
        }
        let mut second = register(server.address, "bob");
        queue(&mut second, "bob");
        assert!(line(&mut first).starts_with("GAME_START 0 "));
        assert!(line(&mut second).starts_with("GAME_START 1 "));

        let mut third = register(server.address, "carol");
        let mut fourth = register(server.address, "dave");
        queue(&mut third, "carol");
        queue(&mut fourth, "dave");
        assert!(line(&mut third).starts_with("GAME_START 0 "));
        assert!(line(&mut fourth).starts_with("GAME_START 1 "));

        #[cfg(target_os = "linux")]
        if mode == "multi-process" {
            let parent = server.child.id();
            let children =
                fs::read_to_string(format!("/proc/{parent}/task/{parent}/children")).unwrap();
            let children: Vec<_> = children.split_whitespace().collect();
            assert_eq!(children.len(), 2, "one child per game");
            for pid in std::iter::once(parent.to_string())
                .chain(children.iter().map(|pid| pid.to_string()))
            {
                let status = fs::read_to_string(format!("/proc/{pid}/status")).unwrap();
                assert!(
                    status.lines().any(|line| line == "Threads:\t1"),
                    "{pid}: process mode created threads"
                );
            }
        }

        drop(first);
        assert_eq!(result(&mut second), "GAMEOVER WIN");
        drop(second);
        send(&mut third, "INPUT H\n");
        loop {
            let message = line(&mut third);
            if message.starts_with("FRAME ") {
                send(&mut third, "INPUT H\n");
            } else {
                assert_eq!(message, "GAMEOVER LOSS", "{mode}");
                break;
            }
        }
        assert_eq!(result(&mut fourth), "GAMEOVER WIN");
        drop(third);
        drop(fourth);

        wait_for("wins not saved", || {
            let board = saved_board(&server);
            (board["bob"]["wins"] == 1 && board["dave"]["wins"] == 1).then_some(())
        });
        send(&mut admin, "LEADERBOARD\n");
        assert_eq!(line(&mut admin), "LEADERBOARD 4");
        let rows: Vec<_> = (0..4).map(|_| line(&mut admin)).collect();
        assert_eq!(
            rows,
            ["1 1016 1 0 0", "2 1016 1 0 0", "3 984 0 1 0", "4 984 0 1 0"]
        );
        let traces = finished_traces(&server, 2);
        for (path, trace) in &traces {
            let frames = trace.lines().next().unwrap().len();
            let expected = if frames == 0 { 0 } else { frames - 1 };
            let path = server
                .directory
                .join("ticks")
                .join(path.file_name().unwrap());
            wait_for("tick sample count differs from replay", || {
                let ticks = fs::read_to_string(&path).ok()?;
                (ticks.lines().count() == expected).then_some(())
            });
        }
        let (_, trace) = traces
            .iter()
            .find(|(_, trace)| trace.contains('H'))
            .unwrap();
        let actions: Vec<_> = trace
            .lines()
            .map(|line| parse_actions(line.as_bytes()).unwrap())
            .collect();
        assert_eq!(actions[0].len(), actions[1].len());
        let resources = Resources::load(Path::new("resources"));
        let mut replay = MultiplayerGame::new([resources.clone(), resources]);
        for (&first, &second) in actions[0].iter().zip(&actions[1]) {
            replay.step([first, second]);
        }
        assert!(replay.games()[0].is_over());
        assert!(!replay.games()[1].is_over());

        #[cfg(target_os = "linux")]
        if mode == "multi-process" {
            let parent = server.child.id();
            for attempt in 0..100 {
                let children =
                    fs::read_to_string(format!("/proc/{parent}/task/{parent}/children")).unwrap();
                if children.trim().is_empty() {
                    break;
                }
                assert!(attempt < 99, "finished children were not reaped");
                thread::sleep(Duration::from_millis(20));
            }
        }
        drop(admin);
        server.restart();
        let mut admin = connect(server.address);
        send(&mut admin, "REGISTER alice\nLEADERBOARD\n");
        assert_eq!(line(&mut admin), "ERR");
        assert_eq!(line(&mut admin), "LEADERBOARD 4");
        for expected in rows {
            assert_eq!(line(&mut admin), expected);
        }
    }
}
