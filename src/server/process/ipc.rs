use std::{
    fs::File,
    io::{self, Read, Write},
    os::{
        fd::{AsRawFd, FromRawFd, OwnedFd, RawFd},
        unix::{net::UnixStream, process::CommandExt},
    },
    process::{Child, Command, Stdio},
};

#[derive(Clone, Copy)]
pub enum ProcessIpc {
    Stdio,
    Pipe,
    Socket,
}

pub(super) struct Channel {
    reader: File,
    writer: File,
}

impl Channel {
    pub fn send(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.writer.write_all(bytes)
    }

    pub fn try_result(&mut self) -> Option<u8> {
        // Probe without waiting so the lobby can keep serving other connections.
        let mut fd = libc::pollfd {
            fd: self.reader.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        if unsafe { libc::poll(&mut fd, 1, 0) } > 0 {
            let mut result = [0];
            if self.reader.read(&mut result).ok() == Some(1) {
                return Some(result[0]);
            }
        }
        None
    }

    fn socket(stream: UnixStream) -> io::Result<Self> {
        Ok(Self {
            reader: File::from(OwnedFd::from(stream.try_clone()?)),
            writer: File::from(OwnedFd::from(stream)),
        })
    }
}

impl ProcessIpc {
    pub(super) fn spawn(self, player_fds: [RawFd; 2]) -> io::Result<(Child, Channel)> {
        let mut command = Command::new(std::env::current_exe()?);
        command.arg("--session-worker");

        let (parent, worker) = match self {
            Self::Stdio => {
                command.stdin(Stdio::piped()).stdout(Stdio::piped());
                let mut child = spawn(&mut command, player_fds.to_vec())?;
                let channel = Channel {
                    reader: File::from(OwnedFd::from(child.stdout.take().unwrap())),
                    writer: File::from(OwnedFd::from(child.stdin.take().unwrap())),
                };
                return Ok((child, channel));
            }
            Self::Pipe => {
                let (worker_read, parent_write) = io::pipe()?;
                let (parent_read, worker_write) = io::pipe()?;
                (
                    Channel {
                        reader: File::from(OwnedFd::from(parent_read)),
                        writer: File::from(OwnedFd::from(parent_write)),
                    },
                    Channel {
                        reader: File::from(OwnedFd::from(worker_read)),
                        writer: File::from(OwnedFd::from(worker_write)),
                    },
                )
            }
            Self::Socket => {
                let (parent, worker) = UnixStream::pair()?;
                (Channel::socket(parent)?, Channel::socket(worker)?)
            }
        };
        let read_fd = worker.reader.as_raw_fd();
        let write_fd = worker.writer.as_raw_fd();
        command
            .arg(read_fd.to_string())
            .arg(write_fd.to_string())
            .stdin(Stdio::null());
        // Keep the worker's ends open through spawn. The parent drops its copies
        // afterward so only the worker can read or write from that end.
        let child = spawn(
            &mut command,
            vec![player_fds[0], player_fds[1], read_fd, write_fd],
        )?;
        Ok((child, parent))
    }
}

fn spawn(command: &mut Command, inherited: Vec<RawFd>) -> io::Result<Child> {
    // Only the new child inherits these descriptors across exec.
    unsafe {
        command.pre_exec(move || {
            for &fd in &inherited {
                if libc::fcntl(fd, libc::F_SETFD, 0) == -1 {
                    return Err(io::Error::last_os_error());
                }
            }
            Ok(())
        });
    }
    command.spawn()
}

pub(super) fn worker_io() -> io::Result<(Box<dyn Read>, Box<dyn Write>)> {
    let mut args = std::env::args().skip(2);
    let Some(reader) = args.next() else {
        return Ok((Box::new(io::stdin()), Box::new(io::stdout())));
    };
    let invalid = || io::Error::new(io::ErrorKind::InvalidInput, "invalid worker channels");
    let reader: RawFd = reader.parse().map_err(|_| invalid())?;
    let writer: RawFd = args
        .next()
        .ok_or_else(invalid)?
        .parse()
        .map_err(|_| invalid())?;
    if reader < 3 || writer < 3 || reader == writer {
        return Err(invalid());
    }
    if unsafe { libc::fcntl(reader, libc::F_GETFD) } == -1
        || unsafe { libc::fcntl(writer, libc::F_GETFD) } == -1
    {
        return Err(invalid());
    }
    // The parent passed separate owned descriptors, even for the socket pair.
    let reader = unsafe { File::from_raw_fd(reader) };
    let writer = unsafe { File::from_raw_fd(writer) };
    Ok((Box::new(reader), Box::new(writer)))
}
