use std::{env, io, net::SocketAddr, path::PathBuf, process};

use p5_tetris::{
    game::resources::Resources,
    server::{self, MatchmakingPolicy, ProcessIpc, ServerOptions},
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
    let mut matchmaking = MatchmakingPolicy::default();
    let mut trace_dir = PathBuf::from("traces");
    let mut tick_stats = None;
    let mut match_stats = None;
    let mut max_ticks = 18000;
    let mut args = env::args().skip(1);
    while let Some(flag) = args.next() {
        let value = args.next().ok_or_else(invalid_args)?;
        match flag.as_str() {
            "--port" => port = Some(value.parse::<u16>().map_err(|_| invalid_args())?),
            "--resources" => resources = Some(PathBuf::from(value)),
            "--mode" => mode = Some(value),
            "--matchmaking" => {
                matchmaking = MatchmakingPolicy::from_name(&value).ok_or_else(invalid_args)?;
            }
            "--ipc" => {
                ipc = Some(ProcessIpc::from_name(&value).ok_or_else(invalid_args)?);
            }
            "--tick-stats" => tick_stats = Some(PathBuf::from(value)),
            "--match-stats" => match_stats = Some(PathBuf::from(value)),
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
    let options = ServerOptions {
        trace_dir,
        tick_stats,
        match_stats,
        max_ticks,
        matchmaking,
    };
    match mode.as_deref() {
        Some("threads") => {
            server::run_threads_with_options(address, Resources::load(&resource_dir), options)
        }
        Some("multi-process") => server::run_processes_with_options(
            address,
            resource_dir,
            ipc.unwrap_or_default(),
            options,
        ),
        Some("async") => {
            let resources = Resources::load(&resource_dir);
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()?
                .block_on(server::run_async_with_options(address, resources, options))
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
