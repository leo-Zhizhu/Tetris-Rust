use super::{
    Attack, BotStrategy, GreedyDrop, HardDrop, Jitter, JustInTimeSearch, Lag, Lookahead, MatchBot,
    MultiPlayerBot, PathSearch, Rotate, Switch,
};
use crate::game::resources::Resources;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum BotKind {
    Greedy,
    Rotate,
    Attack,
    Lookahead,
    Switch,
    Lag,
    Jitter,
    HardDrop,
    Jit,
    PathSearch,
}

impl BotKind {
    pub const ALL: [Self; 10] = [
        Self::Greedy,
        Self::Rotate,
        Self::Attack,
        Self::Lookahead,
        Self::Switch,
        Self::Lag,
        Self::Jitter,
        Self::HardDrop,
        Self::Jit,
        Self::PathSearch,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Greedy => "greedy",
            Self::Rotate => "rotate",
            Self::Attack => "attack",
            Self::Lookahead => "lookahead",
            Self::Switch => "switch",
            Self::Lag => "lag",
            Self::Jitter => "jitter",
            Self::HardDrop => "hard-drop",
            Self::Jit => "jit",
            Self::PathSearch => "path-search",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.name() == name)
    }

    pub fn uses_search_workers(self) -> bool {
        matches!(self, Self::Jit | Self::PathSearch)
    }

    pub fn build(
        self,
        resources: &Resources,
        player: usize,
        seed: [u8; 16],
    ) -> Box<dyn MultiPlayerBot + Send> {
        fn build<S: BotStrategy + Send + 'static>(
            resources: &Resources,
            player: usize,
            seed: [u8; 16],
        ) -> Box<dyn MultiPlayerBot + Send> {
            Box::new(MatchBot::<S>::from_resources(
                resources.clone(),
                player,
                Some(seed),
            ))
        }
        let factory = match self {
            Self::Greedy => build::<GreedyDrop>,
            Self::Rotate => build::<Rotate>,
            Self::Attack => build::<Attack>,
            Self::Lookahead => build::<Lookahead>,
            Self::Switch => build::<Switch>,
            Self::Lag => build::<Lag>,
            Self::Jitter => build::<Jitter>,
            Self::HardDrop => build::<HardDrop>,
            Self::Jit => build::<JustInTimeSearch>,
            Self::PathSearch => build::<PathSearch>,
        };
        factory(resources, player, seed)
    }
}
