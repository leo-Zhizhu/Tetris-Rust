use std::{
    io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use serde::Serialize;
use tokio::{
    fs::{self, File},
    io::{AsyncWriteExt, BufWriter},
    sync::{Semaphore, mpsc},
    task::JoinSet,
    time::{MissedTickBehavior, interval, sleep_until, timeout, timeout_at},
};

use crate::{
    bot::BotKind,
    game::resources::Resources,
    network::{async_client::AsyncClient, client::instance_username},
};

mod bot_driver;
mod workload;
use workload::Schedule;

pub struct LoadOptions {
    pub clients: usize,
    pub server: String,
    pub resources: PathBuf,
    pub namespace: String,
    pub out: PathBuf,
    pub seed: u64,
    pub duration: Duration,
    pub ramp: Duration,
    pub mean_rest: Duration,
    pub wave_period: Duration,
    pub queue_timeout: Duration,
    pub heavy_limit: usize,
    pub reuse_accounts: bool,
}

#[derive(Clone, Copy, Serialize)]
struct Counts {
    bot: &'static str,
    registered: usize,
    idle: usize,
    queued: usize,
    playing: usize,
    stopped: usize,
    started: u64,
    completed: u64,
    errors: u64,
    queue_timeouts: u64,
    queued_at_end: u64,
    playing_at_end: u64,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Idle,
    Queued,
    Playing,
    Stopped,
}

impl Counts {
    fn count(&mut self, phase: Phase) -> &mut usize {
        match phase {
            Phase::Idle => &mut self.idle,
            Phase::Queued => &mut self.queued,
            Phase::Playing => &mut self.playing,
            Phase::Stopped => &mut self.stopped,
        }
    }
}

#[derive(Serialize)]
struct Attempt<'a> {
    username: &'a str,
    bot: &'static str,
    attempt: u64,
    request_ms: Option<u64>,
    queue_ack_us: Option<u64>,
    wait_us: Option<u64>,
    unfinished_wait_us: Option<u64>,
    playing_us: Option<u64>,
    rtt_us: Option<u64>,
    frames: usize,
    status: &'static str,
    result: Option<&'static str>,
    error: Option<String>,
}

struct Client {
    id: usize,
    group: usize,
    username: String,
    kind: BotKind,
    phase: Phase,
}

struct Run {
    options: LoadOptions,
    resources: Arc<Resources>,
    start: Instant,
    stop: tokio::time::Instant,
    counts: Mutex<Vec<Counts>>,
    heavy: Arc<Semaphore>,
    schedule_seed: u64,
}

impl Run {
    fn transition(&self, client: &mut Client, next: Phase) {
        let mut counts = self.counts.lock().unwrap();
        let counts = &mut counts[client.group];
        *counts.count(client.phase) -= 1;
        *counts.count(next) += 1;
        if next == Phase::Playing {
            counts.started += 1;
        }
        client.phase = next;
    }

    fn sample(&self) -> serde_json::Value {
        let counts = self.counts.lock().unwrap();
        let active: usize = counts
            .iter()
            .map(|group| group.queued + group.playing)
            .sum();
        serde_json::json!({
            "elapsed_ms": self.start.elapsed().as_millis() as u64,
            "unix_ms": SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as u64,
            "active_fraction": active as f64 / self.options.clients as f64,
            "bot_types": &*counts,
        })
    }
}

async fn player(mut client: Client, run: Arc<Run>, events: mpsc::Sender<serde_json::Value>) {
    let mut schedule = Schedule::new(run.schedule_seed, client.id, client.group);
    let first_arrival = tokio::time::Instant::from_std(run.start) + schedule.ramp(run.options.ramp);
    sleep_until(first_arrival.min(run.stop)).await;
    let mut attempt = 0;
    while tokio::time::Instant::now() < run.stop {
        let permit = if client.kind.uses_search_workers() {
            match timeout_at(run.stop, run.heavy.clone().acquire_owned()).await {
                Ok(Ok(permit)) => Some(permit),
                _ => break,
            }
        } else {
            None
        };

        attempt += 1;
        let mut row = Attempt {
            username: "",
            bot: client.kind.name(),
            attempt,
            request_ms: None,
            queue_ack_us: None,
            wait_us: None,
            unfinished_wait_us: None,
            playing_us: None,
            rtt_us: None,
            frames: 0,
            status: "completed",
            result: None,
            error: None,
        };
        let mut requested = None;
        let mut playing_since = None;
        tokio::select! {
            biased;
            _ = sleep_until(run.stop) => {
                row.status = match client.phase {
                    Phase::Idle => "stopped_connecting",
                    Phase::Queued => "stopped_queued",
                    Phase::Playing => "stopped_playing",
                    Phase::Stopped => unreachable!(),
                };
            }
            result = async {
                let mut game = AsyncClient::connect(&run.options.server).await?;
                let sent = Instant::now();
                requested = Some(sent);
                row.request_ms = Some(run.start.elapsed().as_millis() as u64);
                run.transition(&mut client, Phase::Queued);
                let (player, seed) = timeout(run.options.queue_timeout, async {
                    game.queue(&client.username).await?;
                    row.queue_ack_us = Some(sent.elapsed().as_micros() as u64);
                    game.game_start().await
                }).await??;
                let started = Instant::now();
                playing_since = Some(started);
                row.wait_us = Some(started.duration_since(sent).as_micros() as u64);
                row.rtt_us = game.rtt().map(|rtt| rtt.as_micros() as u64);
                run.transition(&mut client, Phase::Playing);
                bot_driver::play(game, client.kind, run.resources.clone(), player, seed,
                             started, permit, &mut row.frames).await
            } => match result {
                Ok(result) => row.result = Some(result.as_str()),
                Err(error) => {
                    row.status = match client.phase {
                        Phase::Idle => "connect_error",
                        Phase::Queued if error.kind() == io::ErrorKind::TimedOut => "queue_timeout",
                        Phase::Queued => "queue_error",
                        _ => "game_error",
                    };
                    row.error = Some(error.to_string());
                }
            }
        }
        if row.wait_us.is_none() {
            row.unfinished_wait_us = requested.map(|sent| sent.elapsed().as_micros() as u64);
        }
        row.playing_us = playing_since.map(|started| started.elapsed().as_micros() as u64);
        {
            let mut counts = run.counts.lock().unwrap();
            let counts = &mut counts[client.group];
            match row.status {
                "completed" => counts.completed += 1,
                "stopped_queued" => counts.queued_at_end += 1,
                "stopped_playing" => counts.playing_at_end += 1,
                "stopped_connecting" => {}
                "queue_timeout" => counts.queue_timeouts += 1,
                _ => counts.errors += 1,
            }
        }
        run.transition(&mut client, Phase::Idle);
        row.username = &client.username;
        let failed = row.error.is_some();
        if events
            .send(serde_json::to_value(&row).expect("serialize attempt"))
            .await
            .is_err()
        {
            break;
        }
        let mut rest = schedule.rest(
            run.options.mean_rest,
            run.options.wave_period,
            run.start.elapsed(),
        );
        if failed {
            rest = rest.max(Duration::from_millis(250) + schedule.ramp(Duration::from_millis(500)));
        }
        sleep_until((tokio::time::Instant::now() + rest).min(run.stop)).await;
    }
    run.transition(&mut client, Phase::Stopped);
}

async fn register(options: &LoadOptions, clients: &[Client]) -> io::Result<()> {
    if options.reuse_accounts {
        return Ok(());
    }
    let mut tasks = JoinSet::new();
    for client in clients {
        if tasks.len() == 16 {
            tasks.join_next().await.unwrap()??;
        }
        let address = options.server.clone();
        let name = client.username.clone();
        tasks.spawn(async move {
            let mut connection = AsyncClient::connect(&address).await?;
            connection
                .register(&name)
                .await
                .map_err(|error| io::Error::other(format!("{name}: {error}")))
        });
    }
    while let Some(result) = tasks.join_next().await {
        result??;
    }
    Ok(())
}

async fn jsonl(path: &Path) -> io::Result<BufWriter<File>> {
    Ok(BufWriter::with_capacity(
        64 * 1024,
        File::options()
            .create_new(true)
            .write(true)
            .open(path)
            .await?,
    ))
}

async fn write_row(writer: &mut BufWriter<File>, value: serde_json::Value) -> io::Result<()> {
    let mut bytes = serde_json::to_vec(&value)?;
    bytes.push(b'\n');
    writer.write_all(&bytes).await
}

pub async fn run(options: LoadOptions) -> io::Result<()> {
    if options.clients == 0
        || options.clients > u32::MAX as usize
        || options.heavy_limit == 0
        || options.duration.is_zero()
        || options.wave_period.is_zero()
        || options.queue_timeout.is_zero()
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid load options",
        ));
    }
    let resources = Arc::new(Resources::load(&options.resources));
    let clients: Vec<_> = workload::mix(options.clients)
        .into_iter()
        .enumerate()
        .map(|(id, group)| {
            Ok(Client {
                id,
                group,
                username: instance_username(&options.namespace, id as u32)?,
                kind: BotKind::ALL[group],
                phase: Phase::Idle,
            })
        })
        .collect::<io::Result<_>>()?;
    let mut counts: Vec<_> = BotKind::ALL
        .iter()
        .map(|kind| Counts {
            bot: kind.name(),
            registered: 0,
            idle: 0,
            queued: 0,
            playing: 0,
            stopped: 0,
            started: 0,
            completed: 0,
            errors: 0,
            queue_timeouts: 0,
            queued_at_end: 0,
            playing_at_end: 0,
        })
        .collect();
    for client in &clients {
        counts[client.group].registered += 1;
        counts[client.group].idle += 1;
    }

    fs::create_dir_all(&options.out).await?;
    let mut activity = jsonl(&options.out.join("activity.jsonl")).await?;
    let mut attempts = jsonl(&options.out.join("attempts.jsonl")).await?;
    fs::write(options.out.join("run.json"), serde_json::to_vec_pretty(&serde_json::json!({
        "clients": options.clients, "namespace": options.namespace, "server": options.server,
        "seed": options.seed, "duration_secs": options.duration.as_secs_f64(),
        "ramp_secs": options.ramp.as_secs_f64(), "mean_rest_secs": options.mean_rest.as_secs_f64(),
        "wave_secs": options.wave_period.as_secs_f64(), "heavy_limit": options.heavy_limit,
        "queue_timeout_secs": options.queue_timeout.as_secs_f64(), "reuse_accounts": options.reuse_accounts,
        "bot_types": &counts,
    }))?).await?;
    register(&options, &clients).await?;

    let start = Instant::now();
    let stop = tokio::time::Instant::from_std(start + options.duration);
    let heavy = Arc::new(Semaphore::new(options.heavy_limit));
    let namespace_seed = options
        .namespace
        .bytes()
        .fold(0xcbf29ce484222325_u64, |hash, byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x100000001b3)
        });
    let schedule_seed = options.seed ^ namespace_seed;
    let run = Arc::new(Run {
        start,
        stop,
        counts: Mutex::new(counts),
        heavy,
        schedule_seed,
        options,
        resources,
    });
    let (send, mut events) = mpsc::channel(4096);
    let mut tasks = JoinSet::new();
    for client in clients {
        tasks.spawn(player(client, Arc::clone(&run), send.clone()));
    }
    drop(send);
    let mut clock = interval(Duration::from_secs(1));
    clock.set_missed_tick_behavior(MissedTickBehavior::Skip);
    while !tasks.is_empty() {
        tokio::select! {
            Some(result) = tasks.join_next() => result?,
            Some(event) = events.recv() => write_row(&mut attempts, event).await?,
            _ = clock.tick() => {
                write_row(&mut activity, run.sample()).await?;
                activity.flush().await?;
                attempts.flush().await?;
            }
        }
    }
    while let Some(event) = events.recv().await {
        write_row(&mut attempts, event).await?;
    }
    write_row(&mut activity, run.sample()).await?;
    activity.flush().await?;
    attempts.flush().await?;
    Ok(())
}
