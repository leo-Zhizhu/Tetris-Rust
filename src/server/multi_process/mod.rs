use std::{
    collections::VecDeque,
    io::{self, BufRead, BufReader, Write},
    net::{SocketAddr, TcpStream},
    os::fd::{FromRawFd, RawFd},
    path::PathBuf,
    process::Child,
    time::Duration,
};

use serde::{Deserialize, Serialize};

use super::{
    line_decoder::LineDecoder,
    match_state::{EndReason, MatchEnd, Outcome},
    matchmaking::MatchmakingPolicy,
    metrics::{MatchFiles, MatchInfo, ServerOptions},
    polling::{Connection, MatchWorkers, Session, run_lobby},
};
use crate::game::resources::Resources;

mod transport;
pub use transport::ProcessIpc;

const RESULT_POLL_INTERVAL: Duration = Duration::from_millis(20);

pub fn run_processes(
    address: SocketAddr,
    resource_dir: PathBuf,
    trace_dir: PathBuf,
    max_ticks: usize,
) -> io::Result<()> {
    run_processes_with_ipc(
        address,
        resource_dir,
        trace_dir,
        max_ticks,
        ProcessIpc::default(),
    )
}

pub fn run_processes_with_ipc(
    address: SocketAddr,
    resource_dir: PathBuf,
    trace_dir: PathBuf,
    max_ticks: usize,
    ipc: ProcessIpc,
) -> io::Result<()> {
    run_processes_with_matchmaking(
        address,
        resource_dir,
        trace_dir,
        max_ticks,
        ipc,
        MatchmakingPolicy::Fifo,
    )
}

pub fn run_processes_with_matchmaking(
    address: SocketAddr,
    resource_dir: PathBuf,
    trace_dir: PathBuf,
    max_ticks: usize,
    ipc: ProcessIpc,
    policy: MatchmakingPolicy,
) -> io::Result<()> {
    run_processes_with_options(
        address,
        resource_dir,
        ipc,
        ServerOptions::new(trace_dir, max_ticks, policy),
    )
}

pub fn run_processes_with_options(
    address: SocketAddr,
    resource_dir: PathBuf,
    ipc: ProcessIpc,
    options: ServerOptions,
) -> io::Result<()> {
    Resources::load(&resource_dir);
    let max_ticks = options.max_ticks;
    run_lobby(address, options, |_| {
        Ok(ProcessMatches {
            ipc,
            resource_dir,
            max_ticks,
            running: Vec::new(),
        })
    })
}

#[derive(Serialize, Deserialize)]
struct TransferredPlayer {
    fd: RawFd,
    lines: LineDecoder,
    output: VecDeque<u8>,
}

impl TransferredPlayer {
    fn capture(connection: &mut Connection) -> Self {
        let fd = connection.socket_fd();
        let (lines, output) = connection.take_buffers();
        Self { fd, lines, output }
    }

    unsafe fn restore(self) -> io::Result<Connection> {
        let socket = unsafe { TcpStream::from_raw_fd(self.fd) };
        socket.set_nonblocking(true)?;
        let mut connection = Connection::new(mio::net::TcpStream::from_std(socket))?;
        connection.restore_buffers(self.lines, self.output);
        Ok(connection)
    }
}

#[derive(Serialize, Deserialize)]
struct Setup {
    players: [TransferredPlayer; 2],
    resources: PathBuf,
    files: MatchFiles,
    max_ticks: usize,
}

struct Worker {
    child: Child,
    channel: transport::Channel,
    info: MatchInfo,
    reported: bool,
}

struct ProcessMatches {
    ipc: ProcessIpc,
    resource_dir: PathBuf,
    max_ticks: usize,
    running: Vec<Worker>,
}

impl MatchWorkers for ProcessMatches {
    fn poll_timeout(&self) -> Option<Duration> {
        if self.running.is_empty() {
            None
        } else {
            Some(RESULT_POLL_INTERVAL)
        }
    }

    fn start_match(
        &mut self,
        [mut first, mut second]: [Connection; 2],
        info: &MatchInfo,
        files: MatchFiles,
    ) -> io::Result<()> {
        let setup = Setup {
            players: [
                TransferredPlayer::capture(&mut first),
                TransferredPlayer::capture(&mut second),
            ],
            resources: self.resource_dir.clone(),
            files,
            max_ticks: self.max_ticks,
        };
        let descriptors = [setup.players[0].fd, setup.players[1].fd];
        let mut bytes = serde_json::to_vec(&setup)?;
        bytes.push(b'\n');
        let (mut child, mut channel) = self.ipc.spawn_worker(descriptors)?;
        if let Err(error) = channel.send(&bytes) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(error);
        }
        self.running.push(Worker {
            child,
            channel,
            info: info.clone(),
            reported: false,
        });
        Ok(())
    }

    fn collect_finished(&mut self, mut record_match: impl FnMut(&MatchInfo, Option<MatchEnd>)) {
        self.running.retain_mut(|worker| {
            let exited = matches!(worker.child.try_wait(), Ok(Some(_)));
            if !worker.reported {
                if let Some(code) = worker.channel.try_result() {
                    record_match(&worker.info, decode_end(code));
                    worker.reported = true;
                } else if exited {
                    record_match(&worker.info, None);
                }
            }
            !exited
        });
    }
}

pub fn run_worker() -> io::Result<()> {
    let (reader, mut writer) = transport::worker_io()?;
    let mut input = BufReader::new(reader);
    let mut line = String::new();
    input.read_line(&mut line)?;
    let setup: Setup = serde_json::from_str(&line)?;
    let [first, second] = setup.players;
    let mut session = unsafe { Session::new(first.restore()?, second.restore()?)? };
    let resources = Resources::load(&setup.resources);
    let game = session.play(
        &resources,
        setup.max_ticks,
        setup.files.tick_stats.is_some(),
    )?;
    let code = encode_end(game.end);
    let reported = writer.write_all(&[code]).and_then(|()| writer.flush());
    game.write_files(&setup.files);
    let _ = session.drain();
    reported
}

fn encode_end(end: MatchEnd) -> u8 {
    let reason = match end.reason {
        EndReason::TopOut => 0,
        EndReason::TickCap => 1,
        EndReason::Disconnect => 2,
    };
    let result = match end.outcome {
        Outcome::Winner(player) => player as u8,
        Outcome::Draw => 2,
    };
    reason * 3 + result
}

fn decode_end(code: u8) -> Option<MatchEnd> {
    let reason = match code / 3 {
        0 => EndReason::TopOut,
        1 => EndReason::TickCap,
        2 => EndReason::Disconnect,
        _ => return None,
    };
    let outcome = match code % 3 {
        2 => Outcome::Draw,
        player => Outcome::Winner(player as usize),
    };
    Some(MatchEnd { outcome, reason })
}
