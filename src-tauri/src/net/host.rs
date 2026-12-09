//! Shared limits and events for viewers joining a hosted session.

use serde::Serialize;

pub(crate) const MAX_PLAYERS: usize = 4;
pub(crate) const HOST_FULL_CODE: u32 = 403;
pub(crate) const HOST_FULL_REASON: &[u8] = b"Host is full (4/4)";

pub(crate) const PLAYER_PRESENCE_EVENT: &str = "vmax://player-presence";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct PlayerPresence {
    pub slot: usize,
    pub joined: bool,
}
