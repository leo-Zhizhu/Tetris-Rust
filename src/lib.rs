pub mod bot;
pub mod game;
pub mod local;
pub mod network;
pub mod server;

// Preserve the public paths used by the original simulator and tests.
pub use game::{board as dead_piece, multiplayer, piece, piece_bag as randomizer, resources};
pub use local::{args as input, render};
pub use network::client;
