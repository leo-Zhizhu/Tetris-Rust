use std::{collections::HashMap, fs, io, path::PathBuf, sync::Mutex};

use serde::{Deserialize, Serialize};

use crate::network::messages::{leaderboard_header, leaderboard_row};

use super::{match_state::Outcome, metrics::MatchInfo};

#[derive(Clone, Copy, Serialize, Deserialize)]
struct Record {
    elo: i32,
    wins: u64,
    losses: u64,
    draws: u64,
}

impl Record {
    fn new() -> Self {
        Self {
            elo: 1000,
            wins: 0,
            losses: 0,
            draws: 0,
        }
    }
}

pub(super) struct Leaderboard {
    records: Mutex<HashMap<String, Record>>,
    path: PathBuf,
}

impl Leaderboard {
    pub fn load(path: PathBuf) -> io::Result<Self> {
        let records = match fs::read(&path) {
            Ok(bytes) => serde_json::from_slice(&bytes)?,
            Err(error) if error.kind() == io::ErrorKind::NotFound => HashMap::new(),
            Err(error) => return Err(error),
        };
        Ok(Self {
            records: Mutex::new(records),
            path,
        })
    }

    fn save(&self, records: &HashMap<String, Record>) -> io::Result<()> {
        let temp = self.path.with_extension("tmp");
        fs::write(&temp, serde_json::to_vec(records)?)?;
        fs::rename(temp, &self.path)
    }

    pub fn register(&self, name: &str) -> io::Result<()> {
        let mut records = self.records.lock().unwrap();
        if records.contains_key(name) {
            return Err(io::Error::other("already registered"));
        }
        records.insert(name.to_owned(), Record::new());
        if let Err(error) = self.save(&records) {
            records.remove(name);
            return Err(error);
        }
        Ok(())
    }

    pub fn record_result(&self, info: &MatchInfo, outcome: Outcome) {
        let names = info.players();
        let mut records = self.records.lock().unwrap();
        let first = records[&names[0]];
        let second = records[&names[1]];
        apply_result(&mut records, names, outcome);
        if let Err(error) = self.save(&records) {
            *records.get_mut(&names[0]).unwrap() = first;
            *records.get_mut(&names[1]).unwrap() = second;
            drop(records);
            eprintln!(
                "leaderboard save failed for game {} ({} vs {}, {outcome:?}) at {}: {error}",
                info.id(),
                names[0],
                names[1],
                self.path.display()
            );
        }
    }

    pub fn elo(&self, name: &str) -> Option<i32> {
        let records = self.records.lock().unwrap();
        Some(records.get(name)?.elo)
    }

    pub fn response(&self) -> String {
        let records = self.records.lock().unwrap();
        let mut entries: Vec<_> = records.iter().collect();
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
}

fn apply_result(board: &mut HashMap<String, Record>, names: &[String; 2], outcome: Outcome) {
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
