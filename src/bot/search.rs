use std::{
    collections::{HashMap, HashSet},
    time::Instant,
};

use super::{TetrisAction, locked_score};
use crate::game::{
    Game,
    board::DeadPiece,
    multiplayer::{Incoming, attack_for},
    piece::ActivePiece,
    resources::GameConfig,
    step_piece,
};

pub const ACTIONS: [TetrisAction; 7] = TetrisAction::ALL;

pub struct SearchContext {
    pub board: DeadPiece,
    pub piece: ActivePiece,
}

#[derive(Debug, PartialEq, Eq)]
pub struct SearchResult {
    pub score: i32,
    pub actions: Vec<TetrisAction>,
}

impl SearchResult {
    pub fn better_than(&self, other: &Self) -> bool {
        self.score < other.score
            || (self.score == other.score && self.actions.len() < other.actions.len())
    }
}

struct SearchNode {
    piece: ActivePiece,
    parent: Option<usize>,
    action: TetrisAction,
    frames: usize,
}

struct Landing<'a> {
    piece: &'a ActivePiece,
    nodes: &'a [SearchNode],
    parent: usize,
    action: TetrisAction,
}

impl Landing<'_> {
    fn frames(&self) -> usize {
        self.nodes[self.parent].frames + 1
    }

    fn actions(&self) -> Vec<TetrisAction> {
        let mut actions = vec![self.action];
        let mut index = self.parent;
        while let Some(previous) = self.nodes[index].parent {
            let elapsed = self.nodes[index].frames - self.nodes[previous].frames;
            actions.extend(std::iter::repeat_n(self.nodes[index].action, elapsed));
            index = previous;
        }
        actions.reverse();
        actions
    }
}

pub struct SearchWorker {
    nodes: Vec<SearchNode>,
    visited: HashSet<(i32, i32, usize, u32)>,
}

impl SearchWorker {
    pub fn new() -> Self {
        Self {
            nodes: Vec::new(),
            visited: HashSet::new(),
        }
    }

    pub fn search(
        &mut self,
        context: &SearchContext,
        config: &GameConfig,
        first_action: TetrisAction,
    ) -> Option<SearchResult> {
        let mut best: Option<SearchResult> = None;
        let mut scored = HashSet::new();
        self.landings(
            &context.board,
            &context.piece,
            config,
            &[first_action],
            None,
            |landing| {
                let piece = landing.piece;
                let origin = piece.origin();
                if !scored.insert((origin.x, origin.y, piece.rotation() as usize)) {
                    return;
                }
                let Some(score) = locked_score(piece, &context.board) else {
                    return;
                };
                if best
                    .as_ref()
                    .is_none_or(|old| (score, landing.frames()) < (old.score, old.actions.len()))
                {
                    best = Some(SearchResult {
                        score,
                        actions: landing.actions(),
                    });
                }
            },
        );
        best
    }

    fn landings(
        &mut self,
        board: &DeadPiece,
        piece: &ActivePiece,
        config: &GameConfig,
        first: &[TetrisAction],
        deadline: Option<Instant>,
        mut visit: impl FnMut(Landing<'_>),
    ) {
        self.nodes.clear();
        self.visited.clear();
        self.nodes.push(SearchNode {
            piece: piece.clone(),
            parent: None,
            action: TetrisAction::E,
            frames: 0,
        });
        let limit = if deadline.is_some() { 320 } else { 20_000 };
        let mut floors = HashSet::new();
        let mut next = 0;
        while next < self.nodes.len() {
            if deadline.is_some_and(|end| Instant::now() >= end) {
                break;
            }
            let frames = self.nodes[next].frames + 1;
            for &action in if next == 0 { first } else { &ACTIONS } {
                let mut moved = self.nodes[next].piece.clone();
                if step_piece(&mut moved, board, config, action.into()) {
                    visit(Landing {
                        piece: &moved,
                        nodes: &self.nodes,
                        parent: next,
                        action,
                    });
                    let floor = moved.origin();
                    if deadline.is_some()
                        && action == TetrisAction::H
                        && self.nodes.len() < limit
                        && floor.y < self.nodes[next].piece.origin().y
                        && floors.insert((floor.x, floor.y, moved.rotation() as usize))
                    {
                        // Holding soft drop reaches this floor with time left to slide or kick.
                        let mut sliding = self.nodes[next].piece.clone();
                        for arrival in frames..300 {
                            if step_piece(&mut sliding, board, config, TetrisAction::D.into()) {
                                break;
                            }
                            if sliding.origin().y == floor.y {
                                self.enqueue(sliding, next, TetrisAction::D, arrival);
                                break;
                            }
                        }
                    }
                } else if frames < 300 && self.nodes.len() < limit {
                    self.enqueue(moved, next, action, frames);
                }
            }
            next += 1;
        }
    }

    fn enqueue(&mut self, piece: ActivePiece, parent: usize, action: TetrisAction, frames: usize) {
        let origin = piece.origin();
        let key = (
            origin.x,
            origin.y,
            piece.rotation() as usize,
            piece.frames_since_fall(),
        );
        if self.visited.insert(key) {
            self.nodes.push(SearchNode {
                piece,
                parent: Some(parent),
                action,
                frames,
            });
        }
    }
}

fn board_cost(board: &DeadPiece, pending: usize) -> i32 {
    let garbage = board.garbage_rows();
    let mut holes = 0;
    let mut cover = 0;
    let mut peak = 0;
    let mut roughness = 0;
    let mut previous: Option<i32> = None;
    for x in 0..board.width() {
        let mut height = garbage as i32;
        let mut blocks = 0;
        for y in (garbage..board.height()).rev() {
            if board.occupied(x, y) {
                height = height.max(y as i32 + 1);
                blocks += 1;
            } else if blocks > 0 {
                holes += 1 + blocks / 4;
            }
        }
        if garbage > 0 && !board.occupied(x, garbage - 1) {
            cover = blocks;
        }
        if let Some(last) = previous {
            roughness += (height - last).abs();
        }
        previous = Some(height);
        peak = peak.max(height);
    }
    let danger = (peak + pending as i32 - board.height().saturating_sub(6) as i32).max(0);
    25 * holes + 12 * cover + 3 * roughness + 3 * peak + 10 * danger * danger
}

struct Plan {
    game: Game,
    incoming: Incoming,
    first: Vec<TetrisAction>,
    reward: i32,
    frames: usize,
    cost: i32,
}

impl Plan {
    fn extend(&self, landing: &Landing<'_>) -> Option<Self> {
        let mut game = self.game.clone();
        game.lock_cells(landing.piece.cells());
        let dug = self.game.dead().garbage_rows() - game.dead().garbage_rows();
        let attack = attack_for(game.lines_cleared() - self.game.lines_cleared());
        let mut incoming = self.incoming.clone();
        incoming.elapse(landing.frames() as u32 - 1);
        let sent = incoming.cancel(attack);
        incoming.apply_due(&mut game);
        incoming.elapse(1);
        if game.is_over() {
            return None;
        }

        let reward = self.reward + (36 * attack + 8 * sent + 24 * dug) as i32;
        let frames = self.frames + landing.frames();
        let cost = board_cost(game.dead(), incoming.rows()) - reward + frames as i32;
        let first = if self.first.is_empty() {
            landing.actions()
        } else {
            self.first.clone()
        };
        Some(Self {
            game,
            incoming,
            first,
            reward,
            frames,
            cost,
        })
    }
}

pub(super) fn versus_plan(
    game: &Game,
    incoming: &Incoming,
    deadline: Instant,
) -> Vec<TetrisAction> {
    const WIDTH: usize = 5;
    let mut worker = SearchWorker::new();
    let mut best = vec![TetrisAction::E];
    let mut beam = vec![Plan {
        game: game.clone(),
        incoming: incoming.clone(),
        first: vec![],
        reward: 0,
        frames: 0,
        cost: 0,
    }];
    for _ in 0..3 {
        let mut next: Vec<Plan> = Vec::with_capacity(WIDTH + 1);
        for parent in &beam {
            let piece = parent.game.active().unwrap();
            let mut earliest = HashMap::new();
            worker.landings(
                parent.game.dead(),
                piece,
                game.config(),
                &ACTIONS,
                Some(deadline),
                |landing| {
                    let mut cells = landing.piece.cells().map(|p| (p.x, p.y));
                    cells.sort_unstable();
                    let ready = parent.incoming.ready_after(landing.frames() as u32 - 1);
                    let frames = earliest.entry((cells, ready)).or_insert(usize::MAX);
                    if *frames <= landing.frames() {
                        return;
                    }
                    *frames = landing.frames();
                    let Some(plan) = parent.extend(&landing) else {
                        return;
                    };
                    let index = next.partition_point(|other| {
                        (other.cost, other.frames) <= (plan.cost, plan.frames)
                    });
                    if index < WIDTH {
                        next.insert(index, plan);
                        next.truncate(WIDTH);
                    }
                },
            );
            if Instant::now() >= deadline {
                break;
            }
        }
        let Some(head) = next.first() else { break };
        best.clone_from(&head.first);
        beam = next;
        if Instant::now() >= deadline {
            break;
        }
    }
    best
}

pub fn choose_result(results: Vec<Option<SearchResult>>) -> Option<SearchResult> {
    let mut best: Option<SearchResult> = None;
    for result in results {
        if let Some(result) = result {
            if let Some(previous) = &best {
                if !result.better_than(previous) {
                    continue;
                }
            }
            best = Some(result);
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::{action::Action, resources::Resources};
    use std::{path::Path, time::Duration};

    #[test]
    fn equal_attack_digs_garbage_and_exposes_the_next_hole() {
        let mut resources = Resources::load(Path::new("resources"));
        resources.config.random_seed = [1; 16]; // Starts with I.
        let incoming = Incoming::new(resources.config.random_seed);
        let mut game = Game::new(resources);
        game.add_garbage(1, 4);
        game.add_garbage(1, 7);

        let mut covered = game.clone();
        assert!(covered.step(Action::HardDrop));
        assert_eq!(covered.dead().garbage_rows(), 2);
        assert!(covered.dead().occupied(4, 2));

        let path = versus_plan(&game, &incoming, Instant::now() + Duration::from_secs(2));
        for (index, action) in path.iter().enumerate() {
            assert_eq!(game.step((*action).into()), index + 1 == path.len());
        }
        assert_eq!(
            attack_for(game.lines_cleared()),
            attack_for(covered.lines_cleared())
        );
        assert_eq!(game.dead().garbage_rows(), 1);
        assert!((0..game.dead().height()).all(|y| !game.dead().occupied(7, y)));
    }
}
