use std::{
    io::{BufRead, BufReader, ErrorKind, Write},
    net::{TcpListener, TcpStream},
    path::Path,
    thread,
    time::Duration,
};

use p5_tetris::{
    bot::{BotStrategy, MatchBot, TetrisAction},
    client::{Client, GameResult},
    game::Game,
    resources::Resources,
};

fn accept(listener: TcpListener) -> BufReader<TcpStream> {
    let (stream, _) = listener.accept().unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    BufReader::new(stream)
}

fn expect_line(stream: &mut BufReader<TcpStream>, expected: &str) {
    let mut line = String::new();
    stream.read_line(&mut line).unwrap();
    assert_eq!(line, expected);
}

#[test]
fn register_and_read_leaderboard() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap().to_string();
    let server = thread::spawn(move || {
        let mut stream = accept(listener);
        expect_line(&mut stream, "REGISTER test-bot\n");
        stream.get_mut().write_all(b"OK\n").unwrap();
        expect_line(&mut stream, "REGISTER test-bot\n");
        stream.get_mut().write_all(b"ERR\n").unwrap();
        expect_line(&mut stream, "LEADERBOARD\n");
        stream
            .get_mut()
            .write_all(b"LEADERBOARD 2\n1 1000 0 0 0\n2 900 0 1 0\n")
            .unwrap();
        expect_line(&mut stream, "LEADERBOARD\n");
        stream
            .get_mut()
            .write_all(b"LEADERBOARD 1\n1 test-bot 1000 0 0 0\n")
            .unwrap();
    });

    let mut client = Client::connect(&address).unwrap();
    client.register("test-bot").unwrap();
    assert!(client.register("test-bot").is_err());
    assert_eq!(
        client.leaderboard().unwrap(),
        ["1 1000 0 0 0", "2 900 0 1 0"]
    );
    assert_eq!(
        client.leaderboard().unwrap_err().kind(),
        ErrorKind::InvalidData
    );
    server.join().unwrap();
}

struct BoardCheck;

impl BotStrategy for BoardCheck {
    fn new(resources: &Resources) -> Self {
        assert_eq!(resources.config.random_seed, [5; 16]);
        Self
    }

    fn choose_move(&self, _: &Game, opponent: Option<&Game>) -> TetrisAction {
        if opponent.unwrap().dead().occupied(4, 0) {
            TetrisAction::R
        } else {
            TetrisAction::L
        }
    }
}

#[test]
fn match_uses_server_seed_and_applied_actions() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap().to_string();
    let server = thread::spawn(move || {
        let mut stream = accept(listener);
        expect_line(&mut stream, "MATCHMAKE test-bot\n");
        stream
            .get_mut()
            .write_all(b"QUEUING\nGAME_START 1 6672203272959577714968129557485651205\n")
            .unwrap();
        expect_line(&mut stream, "INPUT L\n");
        stream.get_mut().write_all(b"FRAME 0 H E\n").unwrap();
        expect_line(&mut stream, "INPUT R\n");
        stream.get_mut().write_all(b"GAMEOVER LOSS\n").unwrap();
        let mut extra = String::new();
        assert_eq!(stream.read_line(&mut extra).unwrap(), 0);
    });

    let game = Client::connect(&address)
        .unwrap()
        .matchmake("test-bot")
        .unwrap();
    let bot = MatchBot::<BoardCheck>::for_seeded_player(
        Path::new("resources"),
        game.player(),
        game.seed(),
    );
    assert_eq!(game.play(bot).unwrap(), GameResult::Loss);
    server.join().unwrap();
}
