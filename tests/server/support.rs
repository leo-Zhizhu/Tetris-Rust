use std::{
    fs,
    io::{BufRead, BufReader, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    path::{Path, PathBuf},
    process::{Child, Command},
    sync::atomic::{AtomicUsize, Ordering},
    thread,
    time::{Duration, Instant},
};

type Peer = BufReader<TcpStream>;

pub(super) const MODES: &[(&str, Option<&str>)] = &[
    ("threads", None),
    ("multi-process", None),
    ("multi-process", Some("pipe")),
    ("multi-process", Some("socket")),
    ("async", None),
];

pub(super) struct Server {
    pub(super) child: Child,
    pub(super) directory: PathBuf,
    pub(super) address: SocketAddr,
    command: Command,
}

impl Server {
    pub(super) fn start(mode: &str, ipc: Option<&str>, max_ticks: usize) -> Self {
        Self::start_with_matchmaking(mode, ipc, max_ticks, "fifo", None)
    }

    pub(super) fn start_with_matchmaking(
        mode: &str,
        ipc: Option<&str>,
        max_ticks: usize,
        matchmaking: &str,
        leaderboard: Option<&str>,
    ) -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let directory = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!(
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
        let mut command = Command::new(env!("CARGO_BIN_EXE_tetris-server"));
        if let Some(ipc) = ipc {
            command.args(["--ipc", ipc]);
        }
        if matchmaking != "fifo" {
            command.args(["--matchmaking", matchmaking]);
        }
        let errors = fs::File::create(directory.join("server.log")).unwrap();
        command
            .current_dir(&directory)
            .stderr(errors)
            .args(["--mode", mode, "--port", &address.port().to_string()])
            .arg("--resources")
            .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("resources"))
            .args(["--max-game-ticks", &max_ticks.to_string()])
            .args(["--trace-dir", "traces"])
            .args(["--tick-stats", "ticks"])
            .args(["--match-stats", "matches.jsonl"]);
        let child = command.spawn().unwrap();
        Self {
            child,
            directory,
            address,
            command,
        }
    }

    pub(super) fn game(&self, first: &str, second: &str) -> [Peer; 2] {
        let mut a = register(self.address, first);
        let mut b = register(self.address, second);
        start_match(&mut a, &mut b, [first, second]);
        [a, b]
    }

    pub(super) fn restart(&mut self) {
        self.child.kill().unwrap();
        self.child.wait().unwrap();
        self.child = self.command.spawn().unwrap();
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = fs::remove_dir_all(&self.directory);
    }
}

pub(super) fn connect(address: SocketAddr) -> Peer {
    let socket = wait_for("server did not accept connections", || {
        TcpStream::connect(address).ok()
    });
    socket
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    socket.set_nodelay(true).unwrap();
    BufReader::new(socket)
}

pub(super) fn send(socket: &mut Peer, message: &str) {
    socket.get_mut().write_all(message.as_bytes()).unwrap();
}

pub(super) fn line(socket: &mut Peer) -> String {
    let mut line = String::new();
    assert_ne!(socket.read_line(&mut line).unwrap(), 0);
    line.trim_end_matches('\n').to_owned()
}

pub(super) fn register(address: SocketAddr, name: &str) -> Peer {
    let mut peer = connect(address);
    send(&mut peer, &format!("REGISTER {name}\n"));
    assert_eq!(line(&mut peer), "OK");
    peer
}

pub(super) fn queue(peer: &mut Peer, name: &str) {
    send(peer, &format!("MATCHMAKE {name}\n"));
    assert_eq!(line(peer), "QUEUING");
}

pub(super) fn result(peer: &mut Peer) -> String {
    loop {
        let message = line(peer);
        if !message.starts_with("FRAME ") {
            return message;
        }
    }
}

pub(super) fn wait_for<T>(message: &str, mut check: impl FnMut() -> Option<T>) -> T {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if let Some(value) = check() {
            return value;
        }
        assert!(Instant::now() < deadline, "{message}");
        thread::sleep(Duration::from_millis(10));
    }
}

pub(super) fn saved_board(server: &Server) -> serde_json::Value {
    let bytes = fs::read(server.directory.join("leaderboard.json")).unwrap();
    serde_json::from_slice(&bytes).unwrap()
}

pub(super) fn start_match(first: &mut Peer, second: &mut Peer, names: [&str; 2]) {
    queue(first, names[0]);
    queue(second, names[1]);
    let a = line(first);
    let b = line(second);
    assert_eq!(
        a.strip_prefix("GAME_START 0 ").unwrap(),
        b.strip_prefix("GAME_START 1 ").unwrap(),
    );
}
