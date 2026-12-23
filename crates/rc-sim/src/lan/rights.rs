//! Rights and game modes the integrated server gives its players: commands allowed in the world,
//! command access of the guests, default mode of the world and whether it is imposed. The
//! guests' access and the imposed mode outlive a closing of the local network, not the closing of
//! the world.

use rc_client::{EntityEvent, Event};
use rc_proto::nbt::Nbt;

use crate::server::Server;

/// Changes asked by the world options screen: each value present is a changed one. The server
/// applies them in the order of the fields.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WorldOptions {
    /// Commands allowed in the world (saved with it).
    pub allow_commands: Option<bool>,
    /// The players without rights take the world's default mode.
    pub force_mode: Option<bool>,
    pub default_mode: Option<i32>,
    /// Mode of the host itself.
    pub personal_mode: Option<i32>,
    pub guest_commands: Option<bool>,
    /// Local network: open on this port (closed first when it is open), or closed.
    pub lan: Option<Lan>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lan {
    Closed,
    /// Port 0: a free one, chosen by the system.
    Open(u16),
}

/// What the client of the integrated server reads of it directly, without a packet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HostState {
    pub allow_commands: bool,
    pub default_mode: i32,
    /// Mode of the host player.
    pub personal_mode: i32,
    pub guest_commands: bool,
    pub force_mode: bool,
    /// Port of the local network, `None`: closed.
    pub port: Option<u16>,
}

impl Default for HostState {
    fn default() -> Self {
        let settings = SessionRights::default();
        HostState {
            allow_commands: false,
            default_mode: 0,
            personal_mode: 0,
            guest_commands: settings.guest_commands,
            force_mode: settings.force_mode,
            port: None,
        }
    }
}

/// Settings that last as long as the world is open in this process.
#[derive(Debug, Clone, Copy)]
pub(crate) struct SessionRights {
    /// Commands granted to the guests (worth something only if the world allows commands).
    pub guest_commands: bool,
    /// The world's default mode is imposed on the players without rights.
    pub force_mode: bool,
}

impl Default for SessionRights {
    fn default() -> Self {
        SessionRights { guest_commands: false, force_mode: true }
    }
}

/// Permission level of the players allowed to change game modes: the others can have a mode
/// imposed.
const GAME_MASTER: u8 = 2;

impl Server {
    /// State read by the host's client; to call outside a player swap.
    pub(crate) fn read_host_state(&self) -> HostState {
        HostState {
            allow_commands: self.level.allow_commands,
            default_mode: self.level.game_type,
            personal_mode: self.game_mode,
            guest_commands: self.rights.guest_commands,
            force_mode: self.rights.force_mode,
            port: self.lan.as_ref().map(|l| l.port),
        }
    }

    /// Hands [`Self::read_host_state`] to the host's client.
    pub(crate) fn publish_host_state(&self) {
        *self.host_state.lock().unwrap_or_else(|e| e.into_inner()) = self.read_host_state();
    }

    /// Level of the player of `seat` (`None`: the host, owner of a world with commands).
    pub(crate) fn level_of_seat(&self, seat: Option<usize>) -> u8 {
        match seat {
            None if self.level.allow_commands => 4,
            None => 0,
            Some(_) => super::guest_level(self.level.allow_commands, self.rights.guest_commands),
        }
    }

    /// The mode a guest takes on arrival instead of the one of its file: the world's, when it is
    /// imposed, the world is not hardcore and the guest has no rights.
    pub(crate) fn mode_imposed_on_arrival(&self) -> Option<i32> {
        let imposed = self.rights.force_mode && !self.level.hardcore && self.level_of_seat(Some(0)) < GAME_MASTER;
        imposed.then_some(self.level.game_type)
    }

    /// Every player in game, host first, in the form `as_player` expects.
    fn seats_in_game(&self) -> Vec<Option<usize>> {
        let mut seats = self.other_player_seats();
        seats.push(self.installed_seat());
        seats.sort_unstable();
        seats
    }

    /// Every player without rights takes the world's default mode, when it is imposed (hardcore
    /// or not, open to the local network or not); returns how many changed. Nobody is told.
    pub(crate) fn impose_default_mode(&mut self) -> i32 {
        if !self.rights.force_mode {
            return 0;
        }
        let mode = self.level.game_type;
        let mut changed = 0;
        for seat in self.seats_in_game() {
            if self.level_of_seat(seat) < GAME_MASTER {
                changed += i32::from(self.as_player(seat, |sv| {
                    let changes = sv.game_mode != mode;
                    sv.in_players_world(|sv| sv.set_game_mode(mode));
                    changes
                }));
            }
        }
        changed
    }

    /// Each player gets the level of the current settings, without being told (`send_rights`).
    fn note_rights(&mut self) {
        for seat in self.seats_in_game() {
            let level = self.level_of_seat(seat);
            self.as_player(seat, |sv| sv.cmd.op = level);
        }
    }

    /// Level (event 24 + level) and command tree sent to each player.
    fn send_rights(&mut self) {
        for seat in self.seats_in_game() {
            self.as_player(seat, |sv| {
                let event = super::op_event(sv.cmd.op);
                let _ = sv.send(Event::Entity(EntityEvent::Event { id: sv.player_id, event }));
                sv.send_commands();
            });
        }
    }

    /// Commands allowed or not in the world: without them, the host itself loses its rights, and
    /// takes the world's default mode when it is imposed.
    pub(crate) fn set_allow_commands(&mut self, allow: bool) {
        self.level.allow_commands = allow;
        if let Some(d) = crate::nbtio::get_mut(&mut self.level.root, "Data") {
            crate::nbtio::set(d, "allowCommands", Nbt::Byte(i8::from(allow)));
        }
        self.cmd.data.op_level = i32::from(self.level_of_seat(None));
        self.note_rights();
        self.impose_default_mode();
        self.send_rights();
    }

    pub(crate) fn set_guest_commands(&mut self, granted: bool) {
        self.rights.guest_commands = granted;
        self.note_rights();
        self.send_rights();
        self.impose_default_mode();
    }

    /// Default mode of the world, saved with it.
    pub(crate) fn set_default_mode(&mut self, mode: i32) {
        self.level.game_type = mode;
        if let Some(d) = crate::nbtio::get_mut(&mut self.level.root, "Data") {
            crate::nbtio::set(d, "GameType", Nbt::Int(mode));
        }
    }

    /// `/defaultgamemode`: unlike the screen, it changes the players of a world open to the
    /// local network only, and never those of a hardcore one; returns how many changed.
    pub(crate) fn command_default_mode(&mut self, mode: i32) -> i32 {
        self.set_default_mode(mode);
        if self.lan.is_some() && !self.level.hardcore { self.impose_default_mode() } else { 0 }
    }

    /// The changes of the world options screen, in the game's order; the difficulty and its lock
    /// come before them, by packets.
    pub(crate) fn apply_world_options(&mut self, changes: &WorldOptions) {
        if let Some(allow) = changes.allow_commands {
            self.set_allow_commands(allow);
        }
        if let Some(force) = changes.force_mode {
            self.rights.force_mode = force;
            self.impose_default_mode();
        }
        if let Some(mode) = changes.default_mode {
            self.set_default_mode(mode);
            self.impose_default_mode();
        }
        if let Some(mode) = changes.personal_mode {
            self.as_player(None, |sv| sv.set_game_mode(mode));
        }
        if let Some(granted) = changes.guest_commands {
            self.set_guest_commands(granted);
        }
        if let Some(lan) = changes.lan {
            self.change_local_network(lan);
        }
    }
}
