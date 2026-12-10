use std::{
    cell::RefCell,
    collections::{HashMap, HashSet, VecDeque},
    time::{Duration, Instant},
};

use super::{BotStrategy, TetrisAction};
use crate::game::{
    Game,
    board::DeadPiece,
    multiplayer::{Incoming, MultiplayerGame, attack_for},
    piece::ActivePiece,
    resources::{GameConfig, Resources},
    step_piece,
};

pub struct VersusSearch {
    actions: RefCell<VecDeque<TetrisAction>>,
    incoming: Incoming,
}

impl BotStrategy for VersusSearch {
    fn new(resources: &Resources) -> Self {
        Self {
            actions: RefCell::new(VecDeque::new()),
            incoming: Incoming::new(resources.config.random_seed),
        }
    }

    fn choose_move(&self, game: &Game, _: Option<&Game>) -> TetrisAction {
        if game.is_over() {
            return TetrisAction::E;
        }

        let mut actions = self.actions.borrow_mut();
        if actions.is_empty() {
            let deadline = Instant::now() + Duration::from_millis(4);
            *actions = versus_plan(game, &self.incoming, deadline).into();
        }
        actions[0]
    }

    fn observe_move(&mut self, action: TetrisAction, game: &Game) {
        let actions = self.actions.get_mut();
        if actions.pop_front() != Some(action) || game.is_over() {
            actions.clear();
        }
    }

    fn observe_match(&mut self, action: TetrisAction, game: &MultiplayerGame, player: usize) {
        self.observe_move(action, &game.games()[player]);
        let incoming = game.incoming(player);
        if incoming.rows() > self.incoming.rows() {
            self.actions.get_mut().clear();
        }
        self.incoming.clone_from(incoming);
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

struct LandingSearch {
    nodes: Vec<SearchNode>,
    visited: HashSet<(i32, i32, usize, u32)>,
}

impl LandingSearch {
    fn new() -> Self {
        Self {
            nodes: Vec::new(),
            visited: HashSet::new(),
        }
    }

    fn landings(
        &mut self,
        board: &DeadPiece,
        piece: &ActivePiece,
        config: &GameConfig,
        deadline: Instant,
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
        let limit = 320;
        let mut floors = HashSet::new();
        let mut next = 0;
        while next < self.nodes.len() {
            if Instant::now() >= deadline {
                break;
            }
            let frames = self.nodes[next].frames + 1;
            for action in TetrisAction::ALL {
                let mut moved = self.nodes[next].piece.clone();
                if step_piece(&mut moved, board, config, action.into()) {
                    visit(Landing {
                        piece: &moved,
                        nodes: &self.nodes,
                        parent: next,
                        action,
                    });
                    let floor = moved.origin();
                    if action == TetrisAction::H
                        && self.nodes.len() < limit
                        && floor.y < self.nodes[next].piece.origin().y
                        && floors.insert((floor.x, floor.y, moved.rotation() as usize))
                    {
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
    let safe_height = (board.height() as i32 - 6).max(0);
    let danger = (peak + pending as i32 - safe_height).max(0);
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

fn versus_plan(game: &Game, incoming: &Incoming, deadline: Instant) -> Vec<TetrisAction> {
    const WIDTH: usize = 5;
    let mut worker = LandingSearch::new();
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
                deadline,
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
