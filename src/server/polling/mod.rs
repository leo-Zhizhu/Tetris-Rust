use std::{io, time::Duration};

use mio::Token;

use super::{
    match_state::MatchEnd,
    metrics::{MatchFiles, MatchInfo},
};

mod connection;
mod lobby;
mod session;

pub(super) use connection::Connection;
pub(super) use lobby::run_lobby;
pub(super) use session::Session;

pub(super) const MATCH_FINISHED: Token = Token(1);

pub(super) trait MatchWorkers {
    fn poll_timeout(&self) -> Option<Duration>;

    fn start_match(
        &mut self,
        players: [Connection; 2],
        info: &MatchInfo,
        files: MatchFiles,
    ) -> io::Result<()>;

    fn collect_finished(&mut self, record: impl FnMut(&MatchInfo, Option<MatchEnd>));
}
