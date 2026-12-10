use std::{
    io,
    sync::Arc,
    time::{Duration, Instant},
};

use tokio::sync::{OwnedSemaphorePermit, mpsc, oneshot};

use crate::{
    bot::{BotKind, MultiPlayerBot, TetrisAction},
    game::resources::Resources,
    network::{
        async_client::AsyncClient,
        messages::{GameMessage, GameResult, invalid_message},
    },
};

type Bot = Box<dyn MultiPlayerBot + Send>;

struct Frame {
    applied: Option<[TetrisAction; 2]>,
    received: Instant,
    rtt: Option<Duration>,
}

impl Frame {
    fn decide(&self, bot: &mut dyn MultiPlayerBot) -> TetrisAction {
        if let Some(applied) = &self.applied {
            bot.update_with(applied);
        }
        bot.observe_network(self.received, self.rtt);
        bot.get_move()
    }
}

type Request = (Frame, oneshot::Sender<TetrisAction>);

enum Driver {
    Inline(Bot),
    Search(mpsc::Sender<Request>),
}

impl Driver {
    fn new(
        kind: BotKind,
        resources: Arc<Resources>,
        player: usize,
        seed: [u8; 16],
        permit: Option<OwnedSemaphorePermit>,
    ) -> Self {
        if let Some(permit) = permit {
            let (send, mut receive) = mpsc::channel::<Request>(1);
            tokio::task::spawn_blocking(move || {
                let _permit = permit;
                let mut bot = kind.build(&resources, player, seed);
                while let Some((frame, reply)) = receive.blocking_recv() {
                    if reply.send(frame.decide(&mut *bot)).is_err() {
                        break;
                    }
                }
            });
            Self::Search(send)
        } else {
            Self::Inline(kind.build(&resources, player, seed))
        }
    }

    async fn decide(&mut self, frame: Frame) -> io::Result<TetrisAction> {
        match self {
            Self::Inline(bot) => Ok(frame.decide(&mut **bot)),
            Self::Search(send) => {
                let (reply, action) = oneshot::channel();
                send.send((frame, reply))
                    .await
                    .map_err(|_| io::Error::other("bot worker stopped"))?;
                action
                    .await
                    .map_err(|_| io::Error::other("bot worker stopped"))
            }
        }
    }
}

pub(super) async fn play(
    mut client: AsyncClient,
    kind: BotKind,
    resources: Arc<Resources>,
    player: usize,
    seed: [u8; 16],
    started: Instant,
    permit: Option<OwnedSemaphorePermit>,
    frames: &mut usize,
) -> io::Result<GameResult> {
    let mut driver = Driver::new(kind, resources, player, seed, permit);
    let mut frame = Frame {
        applied: None,
        received: started,
        rtt: client.rtt(),
    };
    loop {
        let action = if client.can_send() {
            driver.decide(frame).await?
        } else {
            TetrisAction::E
        };
        match client.frame(action).await? {
            GameMessage::Frame(tick, applied) if tick == *frames => {
                *frames += 1;
                frame = Frame {
                    applied: Some(applied),
                    received: Instant::now(),
                    rtt: None,
                };
                if kind == BotKind::Jit {
                    frame.rtt = client.rtt();
                }
            }
            GameMessage::Frame(_, _) => return Err(invalid_message()),
            GameMessage::Over(result) => return Ok(result),
        }
    }
}
