use std::{sync::Arc, time::Duration};

use tokio::{
    sync::mpsc,
    time::{Instant, sleep_until, timeout_at},
};

use crate::{bot::TetrisAction, game::resources::Resources, network::TICK_INTERVAL};

use super::{
    super::{
        match_state::{EndReason, Match, MatchEnd, outcome_for_missing},
        metrics::{MatchFiles, MatchInfo},
        tick_stats::TickStats,
    },
    Event,
    connection::Peer,
};

pub(super) async fn run_match(
    peers: [Peer; 2],
    info: MatchInfo,
    resources: Arc<Resources>,
    files: MatchFiles,
    max_ticks: usize,
    events: mpsc::Sender<Event>,
) {
    let mut game = Match::new(&resources, max_ticks);
    for (player, peer) in peers.iter().enumerate() {
        peer.line(game.start_message(player));
    }
    let mut stats = files.tick_stats.as_ref().map(|_| TickStats::default());
    let mut deadline = Instant::now() + TICK_INTERVAL;
    let outcome = loop {
        sleep_until(deadline).await;
        let woke = stats.as_ref().map(|_| std::time::Instant::now());
        let mut applied = [TetrisAction::E; 2];
        let mut disconnected = [false; 2];
        for player in 0..2 {
            let mut input = peers[player].input.lock().unwrap();
            disconnected[player] = input.disconnected;
            applied[player] = input.slot.take().unwrap_or(TetrisAction::E);
        }
        if let Some(outcome) = outcome_for_missing(disconnected) {
            break MatchEnd {
                outcome,
                reason: EndReason::Disconnect,
            };
        }
        if let (Some(stats), Some(woke)) = (&mut stats, woke) {
            stats.record(woke);
        }
        let (frame, outcome) = game.step(applied);
        for peer in &peers {
            peer.line(frame.clone());
        }
        if let Some(outcome) = outcome {
            break outcome;
        }
        deadline += TICK_INTERVAL;
        tokio::task::yield_now().await;
    };
    let deadline = Instant::now() + Duration::from_secs(1);
    let first = peers[0].finish(outcome.outcome.message(0), deadline);
    let second = peers[1].finish(outcome.outcome.message(1), deadline);
    let _ = timeout_at(deadline, async {
        let _ = first.await;
        let _ = second.await;
    })
    .await;
    let _ = events.send(Event::Completed(info, outcome)).await;
    if let Err(error) = tokio::task::spawn_blocking(move || files.write(game, stats)).await {
        eprintln!("could not write game files: {error}");
    }
}
