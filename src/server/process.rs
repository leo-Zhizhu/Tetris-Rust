use std::{
    io::{self, BufRead, BufReader, Read, Write},
    os::unix::process::CommandExt,
    path::PathBuf,
    process::{Child, ChildStdin, ChildStdout, Command, Stdio},
};

use serde::{Deserialize, Serialize};

use super::{
    Lobby,
    connection::{Connection, Transfer},
    leaderboard,
    session::{Outcome, Session},
};
use crate::resources::Resources;

#[derive(Serialize, Deserialize)]
struct Setup {
    players: [Transfer; 2],
    resources: PathBuf,
    trace: PathBuf,
    max_ticks: usize,
}

struct Worker {
    child: Child,
    input: ChildStdin,
    output: ChildStdout,
    names: [String; 2],
    reported: bool,
}

#[derive(Default)]
pub(super) struct Workers(Vec<Worker>);

impl Workers {
    pub fn spawn(
        &mut self,
        players: [Connection; 2],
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
        let mut command = Command::new(std::env::current_exe()?);
        command
            .arg("--session-worker")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped());
        unsafe {
            command.pre_exec(move || {
                for fd in descriptors {
                    if libc::fcntl(fd, libc::F_SETFD, 0) == -1 {
                        return Err(io::Error::last_os_error());
                    }
                }
                Ok(())
            });
        }
        let mut child = command.spawn()?;
        let mut input = child.stdin.take().unwrap();
        let output = child.stdout.take().unwrap();
        let initialize = (|| {
            use std::os::fd::AsRawFd;
            let fd = output.as_raw_fd();
            let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
            if flags == -1
                || unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) } == -1
            {
                return Err(io::Error::last_os_error());
            }
            let mut bytes = serde_json::to_vec(&setup)?;
            bytes.push(b'\n');
            input.write_all(&bytes)
        })();
        if let Err(error) = initialize {
            let _ = child.kill();
            let _ = child.wait();
            return Err(error);
        }
        self.0.push(Worker {
            child,
            input,
            output,
            names,
            reported: false,
        });
        Ok(())
    }

    pub fn collect(&mut self, lobby: &mut Lobby) {
        self.0.retain_mut(|worker| {
            if !worker.reported {
                let mut result = [0];
                match worker.output.read(&mut result) {
                    Ok(1) => {
                        let outcome = match result[0] {
                            0 | 1 => Some(Outcome::Winner(result[0] as usize)),
                            2 => Some(Outcome::Draw),
                            _ => None,
                        };
                        if let Some(outcome) = outcome {
                            leaderboard::record_result(&mut lobby.board, &worker.names, outcome);
                            if let Err(error) =
                                leaderboard::save(&lobby.leaderboard_path, &lobby.board)
                            {
                                eprintln!("could not save leaderboard: {error}");
                            }
                        }
                        for name in &worker.names {
                            lobby.busy.remove(name);
                        }
                        worker.reported = true;
                        let _ = worker.input.write_all(b"!");
                    }
                    Err(error)
                        if error.kind() == io::ErrorKind::WouldBlock
                            || error.kind() == io::ErrorKind::Interrupted => {}
                    _ => {}
                }
            }
            match worker.child.try_wait() {
                Ok(Some(_)) => {
                    for name in &worker.names {
                        if !worker.reported {
                            lobby.busy.remove(name);
                        }
                    }
                    false
                }
                _ => true,
            }
        });
    }
}

pub fn run_worker() -> io::Result<()> {
    let mut input = BufReader::new(io::stdin());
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
    io::stdout().write_all(&[code])?;
    io::stdout().flush()?;
    input.read_exact(&mut [0])?;
    session.finish(outcome)
}
