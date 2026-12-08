use std::{
    fs,
    io::{BufRead, BufReader, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    path::{Path, PathBuf},
    process::{Child, Command},
    thread,
    time::Duration,
};

struct Server {
    child: Child,
    directory: PathBuf,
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

fn line(socket: &mut BufReader<TcpStream>) -> String {
    let mut line = String::new();
    assert_ne!(socket.read_line(&mut line).unwrap(), 0);
    line.trim_end_matches('\n').to_owned()
}

#[test]
fn match_ticks_without_input_and_records_applied_actions() {
    let directory = std::env::temp_dir().join(format!("p6-server-test-{}", std::process::id()));
    fs::create_dir_all(&directory).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    drop(listener);
    let resources = Path::new(env!("CARGO_MANIFEST_DIR")).join("resources");
    let server = Server {
        child: Command::new(env!("CARGO_BIN_EXE_tetris-server"))
            .current_dir(&directory)
            .args(["--mode", "threads", "--port", &address.port().to_string()])
            .arg("--resources")
            .arg(resources)
            .args(["--max-game-ticks", "30", "--trace-dir", "traces"])
            .spawn()
            .unwrap(),
        directory,
    };
    let mut first = connect(address);
    let mut second = connect(address);
    first
        .get_mut()
        .write_all(b"REGISTER alice\nMATCHMAKE alice\n")
        .unwrap();
    assert_eq!(line(&mut first), "OK");
    assert_eq!(line(&mut first), "QUEUING");
    second
        .get_mut()
        .write_all(b"REGISTER bob\nMATCHMAKE bob\n")
        .unwrap();
    assert_eq!(line(&mut second), "OK");
    assert_eq!(line(&mut second), "QUEUING");
    let first_start = line(&mut first);
    let second_start = line(&mut second);
    assert_eq!(
        first_start.strip_prefix("GAME_START 0 ").unwrap(),
        second_start.strip_prefix("GAME_START 1 ").unwrap(),
    );
    first
        .get_mut()
        .write_all(b"INPUT ?\nINPUT L\nINPUT H\n")
        .unwrap();

    let mut first_trace = String::new();
    for tick in 0..30 {
        let frame = line(&mut first);
        assert_eq!(frame, line(&mut second));
        let moves = frame.strip_prefix(&format!("FRAME {tick} ")).unwrap();
        match moves {
            "L E" => first_trace.push('L'),
            "E E" => first_trace.push('E'),
            _ => panic!("unexpected frame {frame}"),
        }
    }
    assert_eq!(first_trace.matches('L').count(), 1);
    assert_eq!(line(&mut first), "GAMEOVER DRAW");
    assert_eq!(line(&mut second), "GAMEOVER DRAW");
    let mut traces = fs::read_dir(server.directory.join("traces")).unwrap();
    let path = traces.next().unwrap().unwrap().path();
    assert_eq!(
        fs::read_to_string(path).unwrap(),
        format!("{first_trace}\n{}\n", "E".repeat(30))
    );
}
