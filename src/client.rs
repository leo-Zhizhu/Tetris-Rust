use std::{
    io::{self, BufReader},
    net::TcpStream,
};

use crate::{
    bot::MultiPlayerBot,
    protocol::{invalid_message, parse_action, parse_game_start, read_line, write_line},
};

pub type Leaderboard = Vec<String>;

#[derive(Debug, PartialEq, Eq)]
pub enum GameResult {
    Win,
    Loss,
    Draw,
}

pub struct Client {
    stream: BufReader<TcpStream>,
}

pub struct GameConnection {
    stream: BufReader<TcpStream>,
    player: usize,
    seed: [u8; 16],
}

fn check_username(username: &str) -> io::Result<()> {
    if username.is_empty()
        || username.len() > 32
        || !username.bytes().all(|byte| byte.is_ascii_graphic())
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid username",
        ));
    }
    Ok(())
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
        write_line(self.stream.get_mut(), &format!("REGISTER {username}"))?;
        match read_line(&mut self.stream)?.as_str() {
            "OK" => Ok(()),
            "ERR" => Err(io::Error::other("registration rejected")),
            _ => Err(invalid_message()),
        }
    }

    pub fn leaderboard(&mut self) -> io::Result<Leaderboard> {
        write_line(self.stream.get_mut(), "LEADERBOARD")?;
        let line = read_line(&mut self.stream)?;
        let count = line
            .strip_prefix("LEADERBOARD ")
            .ok_or_else(invalid_message)?;
        let count = count.parse::<usize>().map_err(|_| invalid_message())?;
        let mut rows = Vec::new();
        for _ in 0..count {
            // The README's format and example disagree about the username column.
            rows.push(read_line(&mut self.stream)?);
        }
        Ok(rows)
    }

    pub fn matchmake(mut self, username: &str) -> io::Result<GameConnection> {
        check_username(username)?;
        write_line(self.stream.get_mut(), &format!("MATCHMAKE {username}"))?;
        let mut line = read_line(&mut self.stream)?;
        if line == "QUEUING" {
            line = read_line(&mut self.stream)?;
        }
        if line == "ERR" {
            return Err(io::Error::other("matchmaking rejected"));
        }
        let (player, seed) = parse_game_start(&line)?;
        Ok(GameConnection {
            stream: self.stream,
            player,
            seed,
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

    pub fn play<B: MultiPlayerBot>(mut self, mut bot: B) -> io::Result<GameResult> {
        let mut tick = 0;
        loop {
            let action = bot.get_move() as u8 as char;
            write_line(self.stream.get_mut(), &format!("INPUT {action}"))?;

            let line = read_line(&mut self.stream)?;
            let mut fields = line.split_ascii_whitespace();
            match fields.next() {
                Some("FRAME") => {
                    let frame = fields.next().ok_or_else(invalid_message)?;
                    let frame = frame.parse::<usize>().map_err(|_| invalid_message())?;
                    let first = parse_action(fields.next())?;
                    let second = parse_action(fields.next())?;
                    if frame != tick || fields.next().is_some() {
                        return Err(invalid_message());
                    }
                    // Only the server's applied actions advance the bot.
                    bot.update_with(&[first, second]);
                    tick += 1;
                }
                Some("GAMEOVER" | "GAME_OVER") => {
                    let result = fields.next();
                    if fields.next().is_some() {
                        return Err(invalid_message());
                    }
                    return match result {
                        Some("WIN") => Ok(GameResult::Win),
                        Some("LOSS" | "LOSE") => Ok(GameResult::Loss),
                        Some("DRAW") => Ok(GameResult::Draw),
                        _ => Err(invalid_message()),
                    };
                }
                _ => return Err(invalid_message()),
            }
        }
    }
}
