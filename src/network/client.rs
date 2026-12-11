use std::{
    io::{self, BufReader},
    net::TcpStream,
    time::Instant,
};

use crate::bot::MultiPlayerBot;

pub use super::messages::GameResult;

use super::latency::round_trip_time;
use super::messages::{
    ERR, GameMessage, LobbyCommand, OK, QUEUING, check_leaderboard_row, input_message,
    invalid_message, parse_game_message, parse_game_start, parse_leaderboard_header, read_line,
    valid_username, write_line,
};

pub type Leaderboard = Vec<String>;

pub struct Client {
    stream: BufReader<TcpStream>,
}

pub struct GameConnection {
    stream: BufReader<TcpStream>,
    player: usize,
    seed: [u8; 16],
    started_at: Instant,
}

fn check_username(username: &str) -> io::Result<()> {
    if !valid_username(username) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid username",
        ));
    }
    Ok(())
}

pub fn instance_username(namespace: &str, index: u32) -> io::Result<String> {
    check_username(namespace)?;
    let username = format!("{namespace}-{index}");
    check_username(&username)?;
    Ok(username)
}

impl Client {
    pub fn connect(server_addr: &str) -> io::Result<Self> {
        let stream = TcpStream::connect(server_addr)?;
        stream.set_nodelay(true)?;
        Ok(Self {
            stream: BufReader::new(stream),
        })
    }

    pub fn register(&mut self, username: &str) -> io::Result<()> {
        check_username(username)?;
        write_line(
            self.stream.get_mut(),
            &LobbyCommand::Register(username).encode(),
        )?;
        match read_line(&mut self.stream)?.as_str() {
            OK => Ok(()),
            ERR => Err(io::Error::other("registration rejected")),
            _ => Err(invalid_message()),
        }
    }

    pub fn leaderboard(&mut self) -> io::Result<Leaderboard> {
        write_line(self.stream.get_mut(), &LobbyCommand::Leaderboard.encode())?;
        let count = parse_leaderboard_header(&read_line(&mut self.stream)?)?;
        let mut rows = Vec::new();
        for _ in 0..count {
            let row = read_line(&mut self.stream)?;
            check_leaderboard_row(&row)?;
            rows.push(row);
        }
        Ok(rows)
    }

    pub fn matchmake(mut self, username: &str) -> io::Result<GameConnection> {
        check_username(username)?;
        write_line(
            self.stream.get_mut(),
            &LobbyCommand::Matchmake(username).encode(),
        )?;
        match read_line(&mut self.stream)?.as_str() {
            QUEUING => {}
            ERR => return Err(io::Error::other("matchmaking rejected")),
            _ => return Err(invalid_message()),
        }
        let line = read_line(&mut self.stream)?;
        let started_at = Instant::now();
        let (player, seed) = parse_game_start(&line)?;
        Ok(GameConnection {
            stream: self.stream,
            player,
            seed,
            started_at,
        })
    }
}

impl GameConnection {
    pub fn player(&self) -> usize {
        self.player
    }

    pub fn seed(&self) -> [u8; 16] {
        self.seed
    }

    pub fn play<B: MultiPlayerBot>(self, mut bot: B) -> io::Result<GameResult> {
        self.play_bot(&mut bot)
    }

    pub fn play_bot(mut self, bot: &mut dyn MultiPlayerBot) -> io::Result<GameResult> {
        let mut tick = 0;
        let mut write_closed = false;
        bot.observe_network(self.started_at, round_trip_time(self.stream.get_ref()));
        loop {
            if !write_closed
                && let Err(error) = write_line(self.stream.get_mut(), &input_message(bot.get_move()))
            {
                match error.kind() {
                    // The final FRAME and GAMEOVER may already be in the read buffer.
                    io::ErrorKind::BrokenPipe | io::ErrorKind::ConnectionReset => write_closed = true,
                    _ => return Err(error),
                }
            }

            let line = read_line(&mut self.stream)?;
            let received_at = Instant::now();
            match parse_game_message(&line)? {
                GameMessage::Frame(frame, actions) => {
                    if frame != tick {
                        return Err(invalid_message());
                    }
                    bot.update_with(&actions);
                    bot.observe_network(received_at, round_trip_time(self.stream.get_ref()));
                    tick += 1;
                }
                GameMessage::Over(result) => return Ok(result),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bot::HardDropBot;
    use std::{
        io::Write,
        net::{Shutdown, TcpListener},
        path::Path,
    };

    #[test]
    fn reads_buffered_draw_after_broken_pipe() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let client = Client::connect(&listener.local_addr().unwrap().to_string()).unwrap();
        let (mut server, _) = listener.accept().unwrap();
        server
            .write_all(b"QUEUING\nGAME_START 0 1\nFRAME 0 E E\nGAMEOVER DRAW\n")
            .unwrap();
        server.shutdown(Shutdown::Write).unwrap();

        let game = client.matchmake("alice").unwrap();
        game.stream.get_ref().shutdown(Shutdown::Write).unwrap();
        let bot = HardDropBot::new(Path::new("resources"));
        assert_eq!(game.play(bot).unwrap(), GameResult::Draw);
    }
}
