pub(crate) mod async_client;
pub mod client;
mod latency;
pub(crate) mod messages;

pub(crate) const TICK_INTERVAL: std::time::Duration = std::time::Duration::from_nanos(16_666_667);
