use std::io::{self, BufRead, Write};

use crate::bot::TetrisAction;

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

pub(crate) fn parse_lobby_command(line: &str) -> Option<LobbyCommand<'_>> {
    let mut fields = line.split_ascii_whitespace();
    let command = fields.next();
    let name = fields.next();
    if fields.next().is_some() {
        return None;
    }
    match (command, name) {
        (Some("REGISTER"), Some(name)) if valid_username(name) => {
            Some(LobbyCommand::Register(name))
        }
        (Some("LEADERBOARD"), None) => Some(LobbyCommand::Leaderboard),
        (Some("MATCHMAKE"), Some(name)) if valid_username(name) => {
            Some(LobbyCommand::Matchmake(name))
        }
        _ => None,
    }
}

pub(crate) fn parse_input(line: &str) -> Option<TetrisAction> {
    let mut fields = line.split_ascii_whitespace();
    if fields.next() != Some("INPUT") {
        return None;
    }
    let action = parse_action(fields.next()).ok();
    if fields.next().is_some() {
        return None;
    }
    action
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
    line.pop();
    Ok(line)
}

pub(crate) fn write_line(writer: &mut impl Write, line: &str) -> io::Result<()> {
    writer.write_all(format!("{line}\n").as_bytes())
}

pub(crate) fn parse_game_start(line: &str) -> io::Result<(usize, [u8; 16])> {
    let mut fields = line.split_ascii_whitespace();
    if fields.next() != Some("GAME_START") {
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

pub(crate) fn parse_action(field: Option<&str>) -> io::Result<TetrisAction> {
    match field {
        Some("C") => Ok(TetrisAction::C),
        Some("W") => Ok(TetrisAction::W),
        Some("L") => Ok(TetrisAction::L),
        Some("R") => Ok(TetrisAction::R),
        Some("D") => Ok(TetrisAction::D),
        Some("H") => Ok(TetrisAction::H),
        Some("E") => Ok(TetrisAction::E),
        _ => Err(invalid_message()),
    }
}
