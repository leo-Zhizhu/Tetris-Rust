use std::{
    io,
    net::SocketAddr,
    path::PathBuf,
    sync::{Arc, mpsc},
    thread,
    time::Duration,
};

use mio::{Registry, Waker};

use super::{
    match_state::MatchEnd,
    matchmaking::MatchmakingPolicy,
    metrics::{MatchFiles, MatchInfo, ServerOptions},
    polling::{Connection, MATCH_FINISHED, MatchWorkers, Session, run_lobby},
};
use crate::game::resources::Resources;

pub fn run_threads(
    address: SocketAddr,
    resources: Resources,
    trace_dir: PathBuf,
    max_ticks: usize,
) -> io::Result<()> {
    run_threads_with_matchmaking(
        address,
        resources,
        trace_dir,
        max_ticks,
        MatchmakingPolicy::Fifo,
    )
}

pub fn run_threads_with_matchmaking(
    address: SocketAddr,
    resources: Resources,
    trace_dir: PathBuf,
    max_ticks: usize,
    policy: MatchmakingPolicy,
) -> io::Result<()> {
    run_threads_with_options(
        address,
        resources,
        ServerOptions::new(trace_dir, max_ticks, policy),
    )
}

pub fn run_threads_with_options(
    address: SocketAddr,
    resources: Resources,
    options: ServerOptions,
) -> io::Result<()> {
    let max_ticks = options.max_ticks;
    run_lobby(address, options, |registry| {
        ThreadMatches::new(registry, resources, max_ticks)
    })
}

struct Completed {
    info: MatchInfo,
    outcome: Option<MatchEnd>,
}

struct ThreadMatches {
    resources: Arc<Resources>,
    max_ticks: usize,
    waker: Arc<Waker>,
    send_result: mpsc::Sender<Completed>,
    results: mpsc::Receiver<Completed>,
}

impl ThreadMatches {
    fn new(registry: &Registry, resources: Resources, max_ticks: usize) -> io::Result<Self> {
        let waker = Arc::new(Waker::new(registry, MATCH_FINISHED)?);
        let (send_result, results) = mpsc::channel();
        Ok(Self {
            resources: Arc::new(resources),
            max_ticks,
            waker,
            send_result,
            results,
        })
    }
}

impl MatchWorkers for ThreadMatches {
    fn poll_timeout(&self) -> Option<Duration> {
        None
    }

    fn start_match(
        &mut self,
        [first, second]: [Connection; 2],
        info: &MatchInfo,
        files: MatchFiles,
    ) -> io::Result<()> {
        let resources = Arc::clone(&self.resources);
        let waker = Arc::clone(&self.waker);
        let send_result = self.send_result.clone();
        let max_ticks = self.max_ticks;
        let info = info.clone();
        thread::Builder::new().spawn(move || {
            let finished = Session::new(first, second).and_then(|mut session| {
                let game = session.play(&resources, max_ticks, files.tick_stats.is_some())?;
                Ok((session, game))
            });
            let outcome = match &finished {
                Ok((_, game)) => Some(game.end),
                Err(error) => {
                    eprintln!("match failed: {error}");
                    None
                }
            };
            if send_result.send(Completed { info, outcome }).is_ok() {
                let _ = waker.wake();
            }
            if let Ok((mut session, game)) = finished {
                game.write_files(&files);
                let _ = session.drain();
            }
        })?;
        Ok(())
    }

    fn collect_finished(&mut self, mut record: impl FnMut(&MatchInfo, Option<MatchEnd>)) {
        for result in self.results.try_iter() {
            record(&result.info, result.outcome);
        }
    }
}
