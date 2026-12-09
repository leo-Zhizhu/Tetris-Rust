use std::{collections::HashMap, fs, io, path::Path};

use serde::{Deserialize, Serialize};

use crate::network::messages::{leaderboard_header, leaderboard_row};

use super::game::Outcome;

#[derive(Serialize, Deserialize)]
pub(super) struct Record {
    elo: i32,
    wins: u64,
    losses: u64,
    draws: u64,
}

impl Record {
    pub fn new() -> Self {
        Self {
            elo: 1000,
            wins: 0,
            losses: 0,
            draws: 0,
        }
    }
}

pub(super) type Leaderboard = HashMap<String, Record>;

pub(super) fn load(path: &Path) -> io::Result<Leaderboard> {
    match fs::read(path) {
        Ok(bytes) => Ok(serde_json::from_slice(&bytes)?),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(HashMap::new()),
        Err(error) => Err(error),
    }
}

pub(super) fn save(path: &Path, board: &Leaderboard) -> io::Result<()> {
    let temp = path.with_extension("tmp");
    fs::write(&temp, serde_json::to_vec(board)?)?;
    fs::rename(temp, path)
}

pub(super) fn register(board: &mut Leaderboard, path: &Path, name: &str) -> io::Result<()> {
    if board.contains_key(name) {
        return Err(io::Error::other("already registered"));
    }
    board.insert(name.to_owned(), Record::new());
    if let Err(error) = save(path, board) {
        board.remove(name);
        return Err(error);
    }
    Ok(())
}

pub(super) fn record_result(board: &mut Leaderboard, names: &[String; 2], outcome: Outcome) {
    let a = board[&names[0]].elo;
    let b = board[&names[1]].elo;
    let expected = 1.0 / (1.0 + 10.0_f64.powf((f64::from(b) - f64::from(a)) / 400.0));
    let score = match outcome {
        Outcome::Winner(0) => 1.0,
        Outcome::Winner(_) => 0.0,
        Outcome::Draw => 0.5,
    };
    let change = (32.0 * (score - expected)).round() as i32;
    for player in 0..2 {
        let record = board.get_mut(&names[player]).unwrap();
        record.elo += if player == 0 { change } else { -change };
        match outcome {
            Outcome::Winner(winner) if winner == player => record.wins += 1,
            Outcome::Winner(_) => record.losses += 1,
            Outcome::Draw => record.draws += 1,
        }
    }
}

pub(super) fn response(board: &Leaderboard) -> String {
    let mut entries: Vec<_> = board.iter().collect();
    entries.sort_by(|(a_name, a), (b_name, b)| b.elo.cmp(&a.elo).then(a_name.cmp(b_name)));
    let mut message = leaderboard_header(entries.len());
    for (index, (_, record)) in entries.iter().enumerate() {
        message.push_str(&leaderboard_row(
            index + 1,
            record.elo,
            record.wins,
            record.losses,
            record.draws,
        ));
    }
    message
}
