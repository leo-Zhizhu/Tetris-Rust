use std::{
    cell::RefCell,
    collections::VecDeque,
    path::Path,
    sync::Arc,
    time::{Duration, Instant},
};

use crate::game::{
    Game,
    action::Action,
    board::DeadPiece,
    multiplayer::{Incoming, MultiplayerGame},
    piece::ActivePiece,
    resources::Resources,
};

pub mod search;
pub mod simulation;

use search::SearchContext;
use simulation::SimulationControl;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum TetrisAction {
    C = b'C',
    W = b'W',
    L = b'L',
    R = b'R',
    D = b'D',
    H = b'H',
    E = b'E',
}

impl TetrisAction {
    pub(crate) const ALL: [Self; 7] = [
        Self::H,
        Self::W,
        Self::C,
        Self::L,
        Self::R,
        Self::D,
        Self::E,
    ];
}

impl From<TetrisAction> for Action {
    fn from(action: TetrisAction) -> Self {
        match action {
            TetrisAction::C => Action::RotateClockwise,
            TetrisAction::W => Action::RotateCounterclockwise,
            TetrisAction::L => Action::Left,
            TetrisAction::R => Action::Right,
            TetrisAction::D => Action::SoftDrop,
            TetrisAction::H => Action::HardDrop,
            TetrisAction::E => Action::Wait,
        }
    }
}

pub trait SinglePlayerBot {
    fn new(config: &Path) -> Self;

    fn get_move(&self) -> TetrisAction;

    fn update_with(&mut self, action: TetrisAction);
}

pub trait MultiPlayerBot {
    fn new(config: &Path) -> Self
    where
        Self: Sized;

    fn get_move(&self) -> TetrisAction;

    fn update_with(&mut self, p_actions: &[TetrisAction]);
}

pub trait BotStrategy {
    fn new(resources: &Resources) -> Self;

    fn choose_move(&self, game: &Game, opponent: Option<&Game>) -> TetrisAction;

    fn observe_move(&mut self, _action: TetrisAction, _game: &Game) {}

    fn observe_match(&mut self, action: TetrisAction, game: &MultiplayerGame, player: usize) {
        self.observe_move(action, &game.games()[player]);
    }
}

pub struct MatchBot<S> {
    strategy: S,
    game: MultiplayerGame,
    player: usize,
}

impl<S: BotStrategy> MatchBot<S> {
    pub fn for_player(config: &Path, player: usize) -> Self {
        Self::start(config, player, None)
    }

    pub fn for_seeded_player(config: &Path, player: usize, seed: [u8; 16]) -> Self {
        Self::start(config, player, Some(seed))
    }

    fn start(config: &Path, player: usize, seed: Option<[u8; 16]>) -> Self {
        assert!(player < 2);
        let mut resources = Resources::load(config);
        if let Some(seed) = seed {
            resources.config.random_seed = seed;
        }
        Self {
            strategy: S::new(&resources),
            game: MultiplayerGame::new([resources.clone(), resources]),
            player,
        }
    }
}

impl<S: BotStrategy> MultiPlayerBot for MatchBot<S> {
    fn new(config: &Path) -> Self {
        Self::for_player(config, 0)
    }

    fn get_move(&self) -> TetrisAction {
        let games = self.game.games();
        self.strategy
            .choose_move(&games[self.player], Some(&games[1 - self.player]))
    }

    fn update_with(&mut self, actions: &[TetrisAction]) {
        assert_eq!(actions.len(), 2);
        self.game.step([actions[0].into(), actions[1].into()]);
        self.strategy
            .observe_match(actions[self.player], &self.game, self.player);
    }
}

pub type HardDropBot = MatchBot<HardDrop>;
pub type GreedyDropBot = MatchBot<GreedyDrop>;

pub struct HardDrop;

impl BotStrategy for HardDrop {
    fn new(_: &Resources) -> Self {
        Self
    }

    fn choose_move(&self, _: &Game, _: Option<&Game>) -> TetrisAction {
        TetrisAction::H
    }
}

pub struct GreedyDrop {
    actions: RefCell<VecDeque<TetrisAction>>,
    incoming: Incoming,
}

impl BotStrategy for GreedyDrop {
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
            let deadline = Instant::now() + Duration::from_millis(8);
            *actions = search::versus_plan(game, &self.incoming, deadline).into();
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

pub struct PathSearchBot {
    game: Game,
    strategy: PathSearch,
}

impl PathSearchBot {
    pub fn game(&self) -> &Game {
        &self.game
    }
}

impl SinglePlayerBot for PathSearchBot {
    fn new(config: &Path) -> Self {
        let resources = Resources::load(config);
        Self {
            strategy: PathSearch::new(&resources),
            game: Game::new(resources),
        }
    }

    fn get_move(&self) -> TetrisAction {
        self.strategy.choose_move(&self.game, None)
    }

    fn update_with(&mut self, action: TetrisAction) {
        self.game.step(action.into());
        self.strategy.observe_move(action, &self.game);
    }
}

pub struct PathSearch {
    simulation: SimulationControl,
    actions: RefCell<VecDeque<TetrisAction>>,
}

impl BotStrategy for PathSearch {
    fn new(resources: &Resources) -> Self {
        Self {
            simulation: SimulationControl::new(Arc::new(resources.clone())),
            actions: RefCell::new(VecDeque::new()),
        }
    }

    fn choose_move(&self, game: &Game, _: Option<&Game>) -> TetrisAction {
        let Some(piece) = game.active() else {
            return TetrisAction::E;
        };

        let mut actions = self.actions.borrow_mut();
        if actions.is_empty() {
            let context = Arc::new(SearchContext {
                board: game.dead().clone(),
                piece: piece.clone(),
            });
            *actions = match self.simulation.search(context) {
                Some(result) => result.actions.into(),
                None => VecDeque::from([TetrisAction::H]),
            };
        }
        actions[0]
    }

    fn observe_move(&mut self, action: TetrisAction, game: &Game) {
        let actions = self.actions.get_mut();
        if actions.pop_front() != Some(action) || game.is_over() {
            actions.clear();
        }
    }
}

pub fn board_score(board: &DeadPiece, lines_cleared: usize) -> i32 {
    let mut heights = vec![0_i32; board.width()];
    let mut holes = 0;
    for col in 0..board.width() {
        let mut found_block = false;
        for row in (0..board.height()).rev() {
            if board.occupied(col, row) {
                if !found_block {
                    heights[col] = (row + 1) as i32;
                    found_block = true;
                }
            } else if found_block {
                holes += 1;
            }
        }
    }
    let mut total_height = 0;
    for &height in &heights {
        total_height += height;
    }
    let mut unevenness = 0;
    for pair in heights.windows(2) {
        unevenness += (pair[0] - pair[1]).abs();
    }
    5 * total_height + 20 * holes + 3 * unevenness - 8 * lines_cleared as i32
}

fn locked_score(piece: &ActivePiece, board: &DeadPiece) -> Option<i32> {
    let cells = piece.cells();
    if !board.can_place(&cells) {
        return None;
    }
    for cell in cells {
        if cell.y >= board.height() as i32 {
            return None;
        }
    }
    let mut trial_board = board.clone();
    trial_board.merge(&cells);
    let lines_cleared = trial_board.clear_full_rows();
    Some(board_score(&trial_board, lines_cleared))
}
