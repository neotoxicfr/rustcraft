//! Names and lore a loot draw writes for one of its entities (`entity` of `set_name` and
//! `set_lore`): the contents of the text (selector, score, NBT) resolved with that entity as the
//! source of a command, while the server is only lent to the draw.

use rc_proto::nbt::Nbt;
use rc_text::Component;

use super::pred::Who;
use crate::commands::args::TextReader;
use crate::commands::ents::E;
use crate::commands::src::Src;
use crate::server::Server;

/// The server lent to a draw, read for an entity which may be out of the lists (a mob that dies).
struct LentTextReader<'s> {
    sv: &'s Server,
    entity: Who<'s>,
    nbt_texts: u32,
}

impl<'s> LentTextReader<'s> {
    fn entity_id(&self) -> E {
        match self.entity {
            Who::E(e) => e,
            Who::Mob(m) => E::Mob(m.id),
            Who::Proj(p) => E::Other(p.id),
            Who::Cloud(c) => E::Other(c.id),
        }
    }

    /// `e` as the draw holds it.
    fn held(&self, e: E) -> Who<'s> {
        if e == self.entity_id() { self.entity } else { Who::E(e) }
    }

    /// The entity as the source of a command with the rights of a game master.
    fn source(&self) -> Src {
        let (e, sv) = (self.entity_id(), self.sv);
        let [yaw, pitch] = match self.entity {
            Who::E(e) => sv.ent_rot(e),
            Who::Mob(m) => [m.yaw, m.pitch],
            Who::Proj(p) => [p.yaw, p.pitch],
            Who::Cloud(c) => c.rot,
        };
        Src {
            entity: Some(e),
            pos: sv.w_pos(self.entity),
            rot: [pitch, yaw],
            dim: sv.dim.name.clone(),
            level: 2,
            name: self.score_name_of(e),
            display: self.display_of(e),
            silent: true,
            ..sv.server_source()
        }
    }
}

impl TextReader for LentTextReader<'_> {
    fn server(&self) -> &Server {
        self.sv
    }

    fn entities(&mut self, src: &Src, selector: &str) -> Vec<E> {
        let dying = match self.entity {
            Who::Mob(m) => Some(m),
            _ => None,
        };
        crate::commands::select::parse(selector).map(|s| self.sv.select_lent(&s, src, dying)).unwrap_or_default()
    }

    fn nbt_of(&mut self, e: E) -> Nbt {
        self.sv.w_nbt(self.held(e))
    }

    fn nbt_texts(&mut self) -> &mut u32 {
        &mut self.nbt_texts
    }

    fn display_of(&self, e: E) -> Component {
        match self.held(e) {
            Who::E(e) => self.sv.ent_display(e),
            w => self.sv.w_display(w),
        }
    }

    fn score_name_of(&self, e: E) -> String {
        self.sv.w_score_name(self.held(e))
    }
}

/// `text` with its contents resolved for `entity`; `None` when they cannot be (the draw then keeps
/// the text as its table writes it, like the game).
pub(super) fn resolve(sv: &Server, entity: Who<'_>, text: &Nbt) -> Option<Nbt> {
    let mut reader = LentTextReader { sv, entity, nbt_texts: 0 };
    let src = reader.source();
    reader.resolve(&src, text, src.entity, 0).ok()
}
