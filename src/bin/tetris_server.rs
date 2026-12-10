use std::{env, io, net::SocketAddr, path::PathBuf, process};

use p5_tetris::{
    game::resources::Resources,
    server::{self, ProcessIpc},
};

fn invalid_args() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, "invalid arguments")
}

fn run() -> io::Result<()> {
    if env::args().nth(1).as_deref() == Some("--session-worker") {
        return server::run_worker();
    }
    let mut port = None;
    let mut resources = None;
    let mut mode = None;
    let mut ipc = None;
    let mut trace_dir = PathBuf::from("traces");
    let mut max_ticks = 18000;
    let mut args = env::args().skip(1);
    while let Some(flag) = args.next() {
        let value = args.next().ok_or_else(invalid_args)?;
        match flag.as_str() {
            "--port" => port = Some(value.parse::<u16>().map_err(|_| invalid_args())?),
            "--resources" => resources = Some(PathBuf::from(value)),
            "--mode" => mode = Some(value),
            "--ipc" => {
                ipc = Some(match value.as_str() {
                    "stdio" => ProcessIpc::Stdio,
                    "pipe" => ProcessIpc::Pipe,
                    "socket" => ProcessIpc::Socket,
                    _ => return Err(invalid_args()),
                });
            }
            "--trace-dir" => trace_dir = PathBuf::from(value),
            "--max-game-ticks" => max_ticks = value.parse().map_err(|_| invalid_args())?,
            _ => return Err(invalid_args()),
        }
    }
    if max_ticks == 0 || (ipc.is_some() && mode.as_deref() != Some("multi-process")) {
        return Err(invalid_args());
    }
    let address = SocketAddr::from(([0, 0, 0, 0], port.ok_or_else(invalid_args)?));
    let resource_dir = resources.ok_or_else(invalid_args)?;
    match mode.as_deref() {
        Some("threads") => server::run_threads(
            address,
            Resources::load(&resource_dir),
            trace_dir,
            max_ticks,
        ),
        Some("multi-process") => server::run_processes_with_ipc(
            address,
            resource_dir,
            trace_dir,
            max_ticks,
            ipc.unwrap_or(ProcessIpc::Stdio),
        ),
        Some("async") => {
            let resources = Resources::load(&resource_dir);
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()?
                .block_on(server::run_async(address, resources, trace_dir, max_ticks))
        }
        _ => Err(invalid_args()),
    }
}

fn main() {
    if let Err(error) = run() {
        eprintln!("{error}");
        process::exit(1);
    }
}
