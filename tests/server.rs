use std::{
    fs,
    io::{BufRead, BufReader, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    path::{Path, PathBuf},
    process::{Child, Command},
    sync::atomic::{AtomicUsize, Ordering},
    thread,
    time::Duration,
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
}

impl Server {
    fn start(mode: &'static str, ipc: Option<&'static str>, max_ticks: usize) -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let directory = std::env::temp_dir().join(format!(
            "p6-server-test-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed),
        ));
        fs::create_dir_all(&directory).unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        drop(listener);
        let child = Self::spawn(&directory, address, mode, ipc, max_ticks);
        Self {
            child,
            directory,
            address,
            mode,
            ipc,
            max_ticks,
        }
    }

    fn spawn(
        directory: &Path,
        address: SocketAddr,
        mode: &str,
        ipc: Option<&str>,
        max_ticks: usize,
    ) -> Child {
        let mut command = Command::new(env!("CARGO_BIN_EXE_tetris-server"));
        if let Some(ipc) = ipc {
            command.args(["--ipc", ipc]);
        }
        command
            .current_dir(directory)
            .args(["--mode", mode, "--port", &address.port().to_string()])
            .arg("--resources")
            .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("resources"))
            .args([
                "--max-game-ticks",
                &max_ticks.to_string(),
                "--trace-dir",
                "traces",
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

#[test]
fn match_ticks_without_input_and_records_applied_actions() {
    for &(mode, ipc) in MODES {
        let server = Server::start(mode, ipc, 30);
        let _idle = connect(server.address);
        let mut first = register(server.address, "alice");
        queue(&mut first, "alice");
        send(&mut first, "MATCHMAKE alice\n");
        assert_eq!(line(&mut first), "ERR");
        send(&mut first, "LEADERBOARD\n");
        assert_eq!(line(&mut first), "LEADERBOARD 1");
        assert_eq!(line(&mut first), "1 1000 0 0 0");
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
        let traces: Vec<_> = fs::read_dir(server.directory.join("traces"))
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .collect();
        assert_eq!(traces.len(), 1);
        assert_eq!(
            fs::read_to_string(&traces[0]).unwrap(),
            format!("{first_trace}\n{}\n", "E".repeat(30)),
        );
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
        // The close and the new connection can arrive in either order.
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

        send(&mut admin, "LEADERBOARD\n");
        assert_eq!(line(&mut admin), "LEADERBOARD 4");
        let rows: Vec<_> = (0..4).map(|_| line(&mut admin)).collect();
        assert_eq!(
            rows,
            ["1 1016 1 0 0", "2 1016 1 0 0", "3 984 0 1 0", "4 984 0 1 0"]
        );
        let saved = fs::read(server.directory.join("leaderboard.json")).unwrap();
        let board: serde_json::Value = serde_json::from_slice(&saved).unwrap();
        assert_eq!(board["alice"]["losses"], 1);
        assert_eq!(board["bob"]["wins"], 1);
        assert_eq!(board["carol"]["losses"], 1);
        assert_eq!(board["dave"]["wins"], 1);

        let traces: Vec<_> = fs::read_dir(server.directory.join("traces"))
            .unwrap()
            .map(|entry| fs::read_to_string(entry.unwrap().path()).unwrap())
            .collect();
        assert_eq!(traces.len(), 2);
        let trace = traces.iter().find(|trace| trace.contains('H')).unwrap();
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
