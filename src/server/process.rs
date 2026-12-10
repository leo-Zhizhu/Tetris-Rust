use std::{
    io::{self, BufRead, BufReader, Read, Write},
    path::PathBuf,
    process::Child,
};

use serde::{Deserialize, Serialize};

use super::{
    connection::{Connection, Transfer},
    game::Outcome,
    session::Session,
};
use crate::game::resources::Resources;

mod ipc;
pub use ipc::ProcessIpc;

#[derive(Serialize, Deserialize)]
struct Setup {
    players: [Transfer; 2],
    resources: PathBuf,
    trace: PathBuf,
    max_ticks: usize,
}

struct Worker {
    child: Child,
    channel: ipc::Channel,
    names: [String; 2],
    reported: bool,
}

pub(super) struct Workers {
    ipc: ProcessIpc,
    running: Vec<Worker>,
}

impl Workers {
    pub fn new(ipc: ProcessIpc) -> Self {
        Self {
            ipc,
            running: Vec::new(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.running.is_empty()
    }

    pub fn spawn(
        &mut self,
        mut players: [Connection; 2],
        names: [String; 2],
        resources: PathBuf,
        trace: PathBuf,
        max_ticks: usize,
    ) -> io::Result<()> {
        let setup = Setup {
            players: [players[0].transfer(), players[1].transfer()],
            resources,
            trace,
            max_ticks,
        };
        let descriptors = [setup.players[0].fd, setup.players[1].fd];
        let mut bytes = serde_json::to_vec(&setup)?;
        bytes.push(b'\n');
        let (mut child, mut channel) = self.ipc.spawn(descriptors)?;
        if let Err(error) = channel.send(&bytes) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(error);
        }
        self.running.push(Worker {
            child,
            channel,
            names,
            reported: false,
        });
        Ok(())
    }

    pub fn collect(&mut self, mut record_match: impl FnMut(&[String; 2], Option<Outcome>)) {
        self.running.retain_mut(|worker| {
            if !worker.reported {
                if let Some(code) = worker.channel.try_result() {
                    let outcome = match code {
                        0 | 1 => Some(Outcome::Winner(code as usize)),
                        2 => Some(Outcome::Draw),
                        _ => None,
                    };
                    record_match(&worker.names, outcome);
                    worker.reported = true;
                    let _ = worker.channel.send(b"!");
                }
            }
            match worker.child.try_wait() {
                Ok(Some(_)) => {
                    if !worker.reported {
                        record_match(&worker.names, None);
                    }
                    false
                }
                _ => true,
            }
        });
    }
}

pub fn run_worker() -> io::Result<()> {
    let (reader, mut writer) = ipc::worker_io()?;
    let mut input = BufReader::new(reader);
    let mut line = String::new();
    input.read_line(&mut line)?;
    let setup: Setup = serde_json::from_str(&line)?;
    let [first, second] = setup.players;
    let mut session = unsafe {
        Session::new(
            Connection::from_transfer(first)?,
            Connection::from_transfer(second)?,
        )?
    };
    let resources = Resources::load(&setup.resources);
    let outcome = session.play(&resources, setup.max_ticks, &setup.trace)?;
    let code = match outcome {
        Outcome::Winner(player) => player as u8,
        Outcome::Draw => 2,
    };
    writer.write_all(&[code])?;
    writer.flush()?;
    input.read_exact(&mut [0])?;
    session.finish(outcome)
}
