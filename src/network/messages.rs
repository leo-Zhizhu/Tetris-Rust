use std::io::{self, BufRead, Write};

use crate::bot::TetrisAction;

pub(crate) const OK: &str = "OK";
pub(crate) const ERR: &str = "ERR";
pub(crate) const QUEUING: &str = "QUEUING";
const REGISTER: &str = "REGISTER";
const MATCHMAKE: &str = "MATCHMAKE";
const LEADERBOARD: &str = "LEADERBOARD";
const GAME_START: &str = "GAME_START";
const INPUT: &str = "INPUT";
const FRAME: &str = "FRAME";
const GAMEOVER: &str = "GAMEOVER";
const WIN: &str = "WIN";
const LOSS: &str = "LOSS";
const DRAW: &str = "DRAW";

#[derive(Debug, PartialEq, Eq)]
pub enum GameResult {
    Win,
    Loss,
    Draw,
}

impl GameResult {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Win => WIN,
            Self::Loss => LOSS,
            Self::Draw => DRAW,
        }
    }

    fn from_token(token: Option<&str>) -> io::Result<Self> {
        match token {
            Some(WIN) => Ok(Self::Win),
            Some(LOSS) => Ok(Self::Loss),
            Some(DRAW) => Ok(Self::Draw),
            _ => Err(invalid_message()),
        }
    }

    pub(crate) fn game_over_line(&self) -> String {
        format!("{GAMEOVER} {}\n", self.as_str())
    }
}

pub(crate) fn valid_username(username: &str) -> bool {
    !username.is_empty()
        && username.len() <= 32
        && username.bytes().all(|byte| byte.is_ascii_graphic())
}

pub(crate) enum LobbyCommand<'a> {
    Register(&'a str),
    Leaderboard,
    Matchmake(&'a str),
}

impl LobbyCommand<'_> {
    pub fn encode(&self) -> String {
        match self {
            Self::Register(name) => format!("{REGISTER} {name}"),
            Self::Leaderboard => LEADERBOARD.to_owned(),
            Self::Matchmake(name) => format!("{MATCHMAKE} {name}"),
        }
    }
}

pub(crate) fn parse_lobby_command(line: &str) -> Option<LobbyCommand<'_>> {
    let mut fields = line.split(' ');
    let command = fields.next();
    let name = fields.next();
    if fields.next().is_some() {
        return None;
    }
    match (command, name) {
        (Some(REGISTER), Some(name)) if valid_username(name) => Some(LobbyCommand::Register(name)),
        (Some(LEADERBOARD), None) => Some(LobbyCommand::Leaderboard),
        (Some(MATCHMAKE), Some(name)) if valid_username(name) => {
            Some(LobbyCommand::Matchmake(name))
        }
        _ => None,
    }
}

pub(crate) fn input_message(action: TetrisAction) -> String {
    let action = action as u8 as char;
    format!("{INPUT} {action}")
}

pub(crate) fn parse_input(line: &str) -> Option<TetrisAction> {
    let mut fields = line.split(' ');
    if fields.next() != Some(INPUT) {
        return None;
    }
    let action = parse_action(fields.next()).ok();
    if fields.next().is_some() {
        return None;
    }
    action
}

pub(crate) fn leaderboard_header(count: usize) -> String {
    format!("{LEADERBOARD} {count}\n")
}

pub(crate) fn parse_leaderboard_header(line: &str) -> io::Result<usize> {
    let (command, count) = line.split_once(' ').ok_or_else(invalid_message)?;
    if command != LEADERBOARD {
        return Err(invalid_message());
    }
    count.parse().map_err(|_| invalid_message())
}

pub(crate) fn leaderboard_row(rank: usize, elo: i32, wins: u64, losses: u64, draws: u64) -> String {
    format!("{rank} {elo} {wins} {losses} {draws}\n")
}

pub(crate) fn check_leaderboard_row(line: &str) -> io::Result<()> {
    let mut fields = line.split(' ');
    let rank = fields.next().ok_or_else(invalid_message)?;
    let elo = fields.next().ok_or_else(invalid_message)?;
    rank.parse::<usize>().map_err(|_| invalid_message())?;
    elo.parse::<i32>().map_err(|_| invalid_message())?;
    for _ in 0..3 {
        let count = fields.next().ok_or_else(invalid_message)?;
        count.parse::<u64>().map_err(|_| invalid_message())?;
    }
    if fields.next().is_some() {
        return Err(invalid_message());
    }
    Ok(())
}

pub(crate) fn game_start_line(player: usize, seed: u128) -> String {
    format!("{GAME_START} {player} {seed}\n")
}

pub(crate) fn frame_line(tick: usize, actions: [TetrisAction; 2]) -> String {
    let first = actions[0] as u8 as char;
    let second = actions[1] as u8 as char;
    format!("{FRAME} {tick} {first} {second}\n")
}

pub(crate) enum GameMessage {
    Frame(usize, [TetrisAction; 2]),
    Over(GameResult),
}

pub(crate) fn parse_game_message(line: &str) -> io::Result<GameMessage> {
    let mut fields = line.split(' ');
    let message = match fields.next() {
        Some(FRAME) => {
            let tick = fields.next().ok_or_else(invalid_message)?;
            let tick = tick.parse().map_err(|_| invalid_message())?;
            let first = parse_action(fields.next())?;
            let second = parse_action(fields.next())?;
            GameMessage::Frame(tick, [first, second])
        }
        Some(GAMEOVER) => GameMessage::Over(GameResult::from_token(fields.next())?),
        _ => return Err(invalid_message()),
    };
    if fields.next().is_some() {
        return Err(invalid_message());
    }
    Ok(message)
}

pub(crate) fn invalid_message() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "invalid server message")
}

pub(crate) fn read_line(reader: &mut impl BufRead) -> io::Result<String> {
    let mut line = String::new();
    if reader.read_line(&mut line)? == 0 {
        return Err(io::Error::new(
            io::ErrorKind::UnexpectedEof,
            "server disconnected",
        ));
    }
    if !line.is_ascii() || line.pop() != Some('\n') {
        return Err(invalid_message());
    }
    Ok(line)
}

pub(crate) fn write_line(writer: &mut impl Write, line: &str) -> io::Result<()> {
    writer.write_all(format!("{line}\n").as_bytes())
}

pub(crate) fn parse_game_start(line: &str) -> io::Result<(usize, [u8; 16])> {
    let mut fields = line.split(' ');
    if fields.next() != Some(GAME_START) {
        return Err(invalid_message());
    }
    let player = match fields.next() {
        Some("0") => 0,
        Some("1") => 1,
        _ => return Err(invalid_message()),
    };
    let seed = fields.next().ok_or_else(invalid_message)?;
    let seed = seed.parse::<u128>().map_err(|_| invalid_message())?;
    if fields.next().is_some() {
        return Err(invalid_message());
    }
    Ok((player, seed.to_le_bytes()))
}

fn parse_action(field: Option<&str>) -> io::Result<TetrisAction> {
    let field = field.ok_or_else(invalid_message)?;
    for action in TetrisAction::ALL {
        if field.as_bytes() == [action as u8] {
            return Ok(action);
        }
    }
    Err(invalid_message())
}
