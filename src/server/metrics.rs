use std::{
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize};

use super::{
    match_state::{Match, MatchEnd, Outcome},
    matchmaking::{MatchmakingPolicy, Ticket},
    tick_stats::TickStats,
};

pub struct ServerOptions {
    pub trace_dir: PathBuf,
    pub tick_stats: Option<PathBuf>,
    pub match_stats: Option<PathBuf>,
    pub max_ticks: usize,
    pub matchmaking: MatchmakingPolicy,
}

impl ServerOptions {
    pub fn new(trace_dir: PathBuf, max_ticks: usize, matchmaking: MatchmakingPolicy) -> Self {
        Self {
            trace_dir,
            tick_stats: None,
            match_stats: None,
            max_ticks,
            matchmaking,
        }
    }

    pub(super) fn files(&self, id: &str) -> MatchFiles {
        let filename = format!("{id}.txt");
        MatchFiles {
            trace: self.trace_dir.join(&filename),
            tick_stats: self.tick_stats.as_ref().map(|dir| dir.join(&filename)),
        }
    }
}

#[derive(Serialize, Deserialize)]
pub(super) struct MatchFiles {
    pub trace: PathBuf,
    pub tick_stats: Option<PathBuf>,
}

impl MatchFiles {
    pub fn write(&self, game: Match, stats: Option<TickStats>) {
        if let Err(error) = fs::write(&self.trace, game.trace()) {
            eprintln!("could not write game trace: {error}");
        }
        if let (Some(path), Some(stats)) = (&self.tick_stats, stats) {
            if let Err(error) = fs::write(path, stats.text()) {
                eprintln!("could not write tick stats: {error}");
            }
        }
    }
}

#[derive(Clone, Serialize)]
pub(super) struct MatchInfo {
    game_id: String,
    players: [String; 2],
    pre_match_elo: [i32; 2],
    queue_us: [u64; 2],
    selected_unix_ms: u64,
}

impl MatchInfo {
    pub fn new<T>(game_id: String, [first, second]: [Ticket<T>; 2], now: Instant) -> Self {
        let first_wait = now.duration_since(first.queued_at).as_micros() as u64;
        let second_wait = now.duration_since(second.queued_at).as_micros() as u64;
        Self {
            game_id,
            players: [first.name, second.name],
            pre_match_elo: [first.elo, second.elo],
            queue_us: [first_wait, second_wait],
            selected_unix_ms: unix_ms(),
        }
    }

    pub fn players(&self) -> &[String; 2] {
        &self.players
    }

    pub fn id(&self) -> &str {
        &self.game_id
    }
}

fn unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

pub(super) fn parent(path: &Path) -> Option<&Path> {
    path.parent().filter(|dir| !dir.as_os_str().is_empty())
}

#[derive(Default)]
pub(super) struct MatchLog {
    bytes: Vec<u8>,
    deadline: Option<Instant>,
}

impl MatchLog {
    pub fn finished(&mut self, policy: MatchmakingPolicy, info: &MatchInfo, end: Option<MatchEnd>) {
        let winner = match end.map(|end| end.outcome) {
            Some(Outcome::Winner(player)) => Some(player),
            _ => None,
        };
        self.append(serde_json::json!({
            "event": "match_finished", "policy": policy.as_str(), "game": info,
            "winner": winner, "reason": end.map(|end| end.reason.as_str()).unwrap_or("worker_failure"),
            "finished_unix_ms": unix_ms(),
        }));
    }

    pub fn cancelled<T>(&mut self, policy: MatchmakingPolicy, ticket: &Ticket<T>) {
        self.append(serde_json::json!({
            "event": "queue_cancelled", "policy": policy.as_str(), "player": ticket.name,
            "elo": ticket.elo, "wait_us": ticket.queued_at.elapsed().as_micros() as u64,
            "unix_ms": unix_ms(),
        }));
    }

    fn append(&mut self, row: serde_json::Value) {
        serde_json::to_writer(&mut self.bytes, &row).expect("write metrics to memory");
        self.bytes.push(b'\n');
        let now = Instant::now();
        if self.bytes.len() >= 64 * 1024 {
            self.deadline = Some(now);
        } else if self.deadline.is_none() {
            self.deadline = Some(now + Duration::from_secs(1));
        }
    }

    pub fn deadline(&self) -> Option<Instant> {
        self.deadline
    }

    pub fn ready(&self) -> bool {
        self.deadline
            .is_some_and(|deadline| Instant::now() >= deadline)
    }

    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    pub fn clear(&mut self) {
        self.bytes.clear();
        self.deadline = None;
    }
}
