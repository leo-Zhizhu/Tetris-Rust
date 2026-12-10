use std::{
    cmp::Reverse,
    collections::{BTreeMap, BTreeSet, BinaryHeap, HashMap},
    hash::Hash,
    ops::Bound::{Excluded, Unbounded},
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum MatchmakingPolicy {
    #[default]
    Fifo,
    Quick,
    Balanced,
    Fair,
}

impl MatchmakingPolicy {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Fifo => "fifo",
            Self::Quick => "quick",
            Self::Balanced => "balanced",
            Self::Fair => "fair",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "fifo" => Some(Self::Fifo),
            "quick" => Some(Self::Quick),
            "balanced" => Some(Self::Balanced),
            "fair" => Some(Self::Fair),
            _ => None,
        }
    }

    fn interval(self) -> Duration {
        match self {
            Self::Fifo => Duration::ZERO,
            Self::Quick => Duration::from_millis(50),
            Self::Balanced => Duration::from_millis(100),
            Self::Fair => Duration::from_millis(250),
        }
    }

    fn max_gap(self, waiting: Duration) -> u32 {
        match self {
            Self::Balanced if waiting >= Duration::from_secs(5) => u32::MAX,
            Self::Balanced if waiting >= Duration::from_secs(2) => 200,
            Self::Balanced => 100,
            Self::Fair if waiting >= Duration::from_secs(5) => 80,
            Self::Fair => 40,
            _ => u32::MAX,
        }
    }
}

pub struct Ticket<PeerId> {
    pub peer: PeerId,
    pub name: String,
    pub elo: i32,
    pub queued_at: Instant,
    order: u64,
}

type RatedTicket = (i32, u64);

#[derive(Eq, Ord, PartialEq, PartialOrd)]
struct RatingPair {
    gap: u32,
    oldest: u64,
    left: RatedTicket,
    right: RatedTicket,
}

impl RatingPair {
    fn new(left: RatedTicket, right: RatedTicket) -> Reverse<Self> {
        Reverse(Self {
            gap: left.0.abs_diff(right.0),
            oldest: left.1.min(right.1),
            left,
            right,
        })
    }
}

pub struct Matchmaker<PeerId> {
    policy: MatchmakingPolicy,
    waiting: BTreeMap<u64, Ticket<PeerId>>,
    by_peer: HashMap<PeerId, u64>,
    next_order: u64,
    next_check: Option<Instant>,
}

impl<PeerId: Copy + Eq + Hash> Matchmaker<PeerId> {
    pub fn new(policy: MatchmakingPolicy) -> Self {
        Self {
            policy,
            waiting: BTreeMap::new(),
            by_peer: HashMap::new(),
            next_order: 0,
            next_check: None,
        }
    }

    pub fn contains(&self, peer: PeerId) -> bool {
        self.by_peer.contains_key(&peer)
    }

    pub fn enqueue(&mut self, peer: PeerId, name: String, elo: i32, now: Instant) -> bool {
        if self.contains(peer) {
            return false;
        }
        let order = self.next_order;
        self.next_order += 1;
        self.restore(
            Ticket {
                peer,
                name,
                elo,
                queued_at: now,
                order,
            },
            now,
        );
        true
    }

    pub(super) fn restore(&mut self, ticket: Ticket<PeerId>, now: Instant) {
        self.by_peer.insert(ticket.peer, ticket.order);
        self.waiting.insert(ticket.order, ticket);
        if self.waiting.len() == 2 {
            self.next_check = Some(now + self.policy.interval());
        }
    }

    pub fn cancel(&mut self, peer: PeerId) -> Option<Ticket<PeerId>> {
        let order = *self.by_peer.get(&peer)?;
        let ticket = self.take(order);
        if self.waiting.len() < 2 {
            self.next_check = None;
        }
        Some(ticket)
    }

    pub(super) fn remove_if(&mut self, mut remove: impl FnMut(&Ticket<PeerId>) -> bool) {
        self.waiting.retain(|_, ticket| {
            if remove(ticket) {
                self.by_peer.remove(&ticket.peer);
                false
            } else {
                true
            }
        });
        if self.waiting.len() < 2 {
            self.next_check = None;
        }
    }

    pub fn next_check(&self) -> Option<Instant> {
        self.next_check
    }

    pub fn take_pairs(&mut self, now: Instant) -> Vec<[Ticket<PeerId>; 2]> {
        if !self.next_check.is_some_and(|deadline| now >= deadline) {
            return Vec::new();
        }
        let pairs = match self.policy {
            MatchmakingPolicy::Fifo => self.pair_fifo(),
            MatchmakingPolicy::Quick => self.pair_quick(),
            MatchmakingPolicy::Balanced => self.pair_oldest_first(now),
            MatchmakingPolicy::Fair => self.pair_closest_first(now),
        };
        self.next_check = if self.waiting.len() >= 2 {
            Some(now + self.policy.interval())
        } else {
            None
        };
        pairs
    }

    fn take(&mut self, order: u64) -> Ticket<PeerId> {
        let ticket = self.waiting.remove(&order).unwrap();
        self.by_peer.remove(&ticket.peer);
        ticket
    }

    fn pair_fifo(&mut self) -> Vec<[Ticket<PeerId>; 2]> {
        let mut pairs = Vec::new();
        while self.waiting.len() >= 2 {
            let first = self.waiting.pop_first().unwrap().1;
            let second = self.waiting.pop_first().unwrap().1;
            self.by_peer.remove(&first.peer);
            self.by_peer.remove(&second.peer);
            pairs.push([first, second]);
        }
        pairs
    }

    fn pair_quick(&mut self) -> Vec<[Ticket<PeerId>; 2]> {
        let count = self.waiting.len() / 2 * 2;
        let mut rated: Vec<_> = self
            .waiting
            .values()
            .take(count)
            .map(|ticket| (ticket.elo, ticket.order))
            .collect();
        rated.sort_unstable();
        let mut pairs = Vec::with_capacity(count / 2);
        for pair in rated.chunks_exact(2) {
            let first = pair[0].1.min(pair[1].1);
            let second = pair[0].1.max(pair[1].1);
            pairs.push([self.take(first), self.take(second)]);
        }
        pairs
    }

    fn pair_oldest_first(&mut self, now: Instant) -> Vec<[Ticket<PeerId>; 2]> {
        let mut ratings: BTreeSet<_> = self
            .waiting
            .values()
            .map(|ticket| (ticket.elo, ticket.order))
            .collect();
        let order: Vec<_> = self.waiting.keys().copied().collect();
        let mut pairs = Vec::new();
        for id in order {
            let Some(ticket) = self.waiting.get(&id) else {
                continue;
            };
            let elo = ticket.elo;
            let max_gap = self.policy.max_gap(now.duration_since(ticket.queued_at));
            ratings.remove(&(elo, id));
            if let Some((other_elo, other_id)) = nearest(elo, &ratings) {
                if elo.abs_diff(other_elo) <= max_gap {
                    ratings.remove(&(other_elo, other_id));
                    pairs.push([self.take(id), self.take(other_id)]);
                    continue;
                }
            }
            ratings.insert((elo, id));
        }
        pairs
    }

    fn pair_closest_first(&mut self, now: Instant) -> Vec<[Ticket<PeerId>; 2]> {
        let mut ratings: BTreeSet<_> = self
            .waiting
            .values()
            .map(|ticket| (ticket.elo, ticket.order))
            .collect();
        let mut candidates: BinaryHeap<_> = ratings
            .iter()
            .copied()
            .zip(ratings.iter().copied().skip(1))
            .map(|(left, right)| RatingPair::new(left, right))
            .collect();
        let mut pairs = Vec::new();
        while let Some(Reverse(pair)) = candidates.pop() {
            if !ratings.contains(&pair.left) || !ratings.contains(&pair.right) {
                continue;
            }
            let age = now.duration_since(self.waiting[&pair.oldest].queued_at);
            if pair.gap > self.policy.max_gap(age) {
                continue;
            }
            let before = ratings.range(..pair.left).next_back().copied();
            let after = ratings
                .range((Excluded(pair.right), Unbounded))
                .next()
                .copied();
            ratings.remove(&pair.left);
            ratings.remove(&pair.right);
            if let (Some(before), Some(after)) = (before, after) {
                candidates.push(RatingPair::new(before, after));
            }

            let newer = pair.left.1.max(pair.right.1);
            pairs.push([self.take(pair.oldest), self.take(newer)]);
        }
        pairs
    }
}

fn nearest(elo: i32, ratings: &BTreeSet<RatedTicket>) -> Option<RatedTicket> {
    let higher = ratings.range((elo, 0)..).next();
    let lower = ratings
        .range(..(elo, 0))
        .next_back()
        .and_then(|&(rating, _)| ratings.range((rating, 0)..).next());
    [lower, higher]
        .into_iter()
        .flatten()
        .copied()
        .min_by_key(|&(rating, age)| (elo.abs_diff(rating), age))
}
