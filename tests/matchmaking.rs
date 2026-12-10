use std::time::{Duration, Instant};

use p5_tetris::server::matchmaking::{Matchmaker, MatchmakingPolicy};

fn queue(policy: MatchmakingPolicy, now: Instant, ratings: &[i32]) -> Matchmaker<usize> {
    let mut matcher = Matchmaker::new(policy);
    for (peer, &elo) in ratings.iter().enumerate() {
        matcher.enqueue(peer, format!("bot-{peer}"), elo, now);
    }
    matcher
}

fn pairs(matcher: &mut Matchmaker<usize>, now: Instant) -> Vec<[usize; 2]> {
    matcher
        .take_pairs(now)
        .into_iter()
        .map(|pair| pair.map(|ticket| ticket.peer))
        .collect()
}

#[test]
fn fifo_starts_immediately_and_quick_sorts_a_short_batch() {
    let now = Instant::now();
    let ratings = [1600, 700, 1580, 705, 700];
    let mut fifo = queue(MatchmakingPolicy::Fifo, now, &ratings);
    let mut quick = queue(MatchmakingPolicy::Quick, now, &ratings);

    assert_eq!(pairs(&mut fifo, now), [[0, 1], [2, 3]]);
    assert!(pairs(&mut quick, now).is_empty());
    assert_eq!(
        pairs(&mut quick, now + Duration::from_millis(50)),
        [[1, 3], [0, 2]]
    );
    assert!(quick.contains(4));
}

#[test]
fn balanced_widens_and_then_admits_any_gap() {
    let now = Instant::now();
    let mut balanced = queue(MatchmakingPolicy::Balanced, now, &[1000, 1160]);
    assert!(pairs(&mut balanced, now + Duration::from_millis(100)).is_empty());
    assert_eq!(pairs(&mut balanced, now + Duration::from_secs(2)), [[0, 1]]);

    let mut sparse = queue(MatchmakingPolicy::Balanced, now, &[700, 1600]);
    assert!(pairs(&mut sparse, now + Duration::from_secs(4)).is_empty());
    assert_eq!(pairs(&mut sparse, now + Duration::from_secs(5)), [[0, 1]]);
}

#[test]
fn fair_pairs_other_players_without_breaking_its_cap() {
    let now = Instant::now();
    let mut fair = queue(MatchmakingPolicy::Fair, now, &[1600, 1000, 980, 1010, 1012]);
    assert_eq!(
        pairs(&mut fair, now + Duration::from_millis(250)),
        [[3, 4], [1, 2]]
    );
    fair.enqueue(5, "nearby".into(), 1519, now + Duration::from_secs(1));
    assert!(pairs(&mut fair, now + Duration::from_secs(30)).is_empty());
    fair.cancel(5).unwrap();

    let later = now + Duration::from_secs(31);
    fair.enqueue(5, "nearby".into(), 1540, later);
    assert_eq!(
        pairs(&mut fair, later + Duration::from_millis(250)),
        [[0, 5]]
    );
}
