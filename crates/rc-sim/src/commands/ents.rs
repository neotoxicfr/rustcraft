//! Uniform access to singleplayer entities for commands: player, simulated mobs (S4),
//! dropped items and orbs (S2), other entities read from the world (frozen, NBT only), those of
//! `loose_ents.rs`.

use rc_client::{EntityEvent, Event};
use rc_proto::nbt::Nbt;
use rc_text::{Component, HoverEvent};

use super::loose_ents::{Loose, kept_axes};
use crate::decoration::synced_position;
use crate::mobs::recent::vibration::Src;
use crate::nbtio;
use crate::server::Server;

#[cfg(test)]
thread_local! {
    /// Tests: entity display names built by this thread (`ent_display`), to prove that a
    /// silent function names nobody.
    pub(crate) static DISPLAY_NAMES_BUILT: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Designated entity (network identifier, except the player).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum E {
    /// The installed player: the host, or the LAN guest whose state is installed.
    Player,
    Mob(i32),
    Item(i32),
    Orb(i32),
    Other(i32),
    /// Another player of the world open to the local network, by its entity identifier
    /// (`other_players.rs`).
    OtherPlayer(i32),
}

impl E {
    /// A player of the list, installed or not.
    pub fn is_player(self) -> bool {
        matches!(self, E::Player | E::OtherPlayer(_))
    }
}

impl Server {
    /// All living entities of the open world, in order of addition (identifiers).
    pub fn all_ents(&self) -> Vec<E> {
        let mut out = Vec::new();
        if !self.life.vit.dead {
            out.push(E::Player);
        }
        let mut rest: Vec<E> = Vec::new();
        rest.extend(self.mobs.list.iter().filter(|m| m.alive()).map(|m| E::Mob(m.id)));
        // An item or orb killed during the entity walk keeps its slot until the walk ends, but
        // has already left the world.
        rest.extend(self.life.drops.iter().filter(|d| !d.is_removed()).map(|d| E::Item(d.id)));
        rest.extend(self.life.orbs.iter().filter(|o| !o.is_removed()).map(|o| E::Orb(o.id)));
        for l in self.entities.values() {
            rest.extend(l.iter().map(|(id, _)| E::Other(*id)));
        }
        // F15: End crystals.
        rest.extend(self.mobs.end.snapshots.iter().map(|(id, _)| E::Other(*id)));
        // G5-F06: minecarts.
        rest.extend(self.carts.list.iter().flatten().filter(|c| !c.removed).map(|c| E::Other(c.id)));
        rest.extend(self.entity_lists().loose().map(|l| E::Other(l.id())));
        rest.sort_by_key(|e| self.ent_id(*e));
        out.extend(rest);
        out
    }

    pub fn ent_id(&self, e: E) -> i32 {
        match e {
            E::Player => self.player_id,
            E::Mob(i) | E::Item(i) | E::Orb(i) | E::Other(i) | E::OtherPlayer(i) => i,
        }
    }

    pub(crate) fn other(&self, id: i32) -> Option<&Nbt> {
        self.kept_entity_slot(id)
            .map(|(c, k)| &self.entities[&c][k].1)
            .or_else(|| self.end_other(id)) // F15
            .or_else(|| self.cart_ref(id).map(|c| &c.nbt)) // G5-F06: fields kept (name, tags)
            // L10-COMBAT: the entity exploding right now, out of its list.
            .or_else(|| self.proj.blast_ent.as_ref().filter(|(i, _)| *i == id).map(|(_, n)| n))
    }

    /// Compound of `id` for a change. A kept compound's chunk is marked so the next save
    /// rewrites it (otherwise `/data`, `/tag` or `/tp` on it would be lost at reload).
    pub(crate) fn other_mut(&mut self, id: i32) -> Option<&mut Nbt> {
        if self.cart_ref(id).is_some() {
            return self.cart_mut(id).map(|c| &mut c.nbt); // G5-F06: saved with the live minecarts
        }
        let (chunk, k) = self.kept_entity_slot(id)?;
        self.life.drop_chunks.insert(chunk);
        self.entities.get_mut(&chunk).map(|l| &mut l[k].1)
    }

    /// Chunk whose list holds the kept compound `id`, and its index there.
    pub(crate) fn kept_entity_slot(&self, id: i32) -> Option<((i32, i32), usize)> {
        self.kept_index.find(&self.entities, id)
    }

    /// After a kept compound's position changed: when it now lies in another chunk, its entry
    /// moves to that chunk's list, as the game files an entity under the chunk of its position
    /// (saved there, shown and forgotten with it). Both chunks are rewritten at the next save,
    /// and clients see it leave or enter the chunks they were sent. A destination never read
    /// keeps nothing (its file would be overwritten without its own entities): the entry stays.
    pub(crate) fn refile_kept_entity(&mut self, id: i32) -> KeptEntityMove {
        let Some((from, k)) = self.kept_entity_slot(id) else { return KeptEntityMove::SameChunk };
        let n = &self.entities[&from][k].1;
        let to = crate::decoration::chunk_of(nbtio::f64s::<3>(n.get("Pos")).unwrap_or_default());
        if to == from || !self.chunks.contains_key(&to) {
            return KeptEntityMove::SameChunk;
        }
        let (_, n) = self.entities.get_mut(&from).expect("entry found above").remove(k);
        let visible = crate::decoration::client_visible(&n);
        let list = self.entities.entry(to).or_default();
        list.push((id, n));
        self.kept_index.placed(id, to, list.len() - 1);
        self.life.drop_chunks.extend([from, to]);
        self.deco_moved_to_chunk(id, to);
        // Player by player: those holding both chunks follow the move, the others lose it or are
        // given it.
        let (before, now) = (self.holders_of_chunk(from), self.holders_of_chunk(to));
        let follow = before.and(now);
        if visible {
            let (lost, given) = (before.without(now), now.without(before));
            if !lost.is_empty() {
                self.to_audience(lost, || {
                    let _ = self.send(Event::Entity(EntityEvent::Remove(vec![id])));
                });
            }
            if !given.is_empty()
                && let Some(n) = self.other(id).cloned()
            {
                self.deco_announce_to(given, id, &n, !follow.is_empty());
                if let Some(pos) = crate::decoration::tracked_position(&n).filter(|_| follow.is_empty()) {
                    self.deco_announced_at(id, pos);
                }
            }
        }
        match (follow.is_empty(), visible && before.or(now) != follow) {
            (false, _) => KeptEntityMove::InView,
            (true, true) => KeptEntityMove::ViewChanged,
            (true, false) => KeptEntityMove::OutOfView,
        }
    }

    /// G5-F06: designated minecart.
    pub(crate) fn cart_of(&self, e: E) -> Option<&crate::minecart::Cart> {
        match e {
            E::Other(i) => self.cart_ref(i),
            _ => None,
        }
    }

    /// Whether `e` stands in the world the server works in (the player always does); a parked
    /// world answers through the same lists test (`entity_worlds.rs`).
    pub fn ent_exists(&self, e: E) -> bool {
        match e {
            E::Player => true,
            // Like the installed player, another player in game stands wherever a command looks.
            E::OtherPlayer(id) => self.other_player(id).is_some(),
            _ => self.entity_lists().holds(e),
        }
    }

    pub fn ent_type(&self, e: E) -> String {
        if let Some(c) = self.cart_of(e) {
            return c.kind.name().to_owned();
        }
        match e {
            E::Player | E::OtherPlayer(_) => "minecraft:player".into(),
            E::Mob(i) => self.mobs.mob_ref_any(i).map_or_else(String::new, |m| m.kind.info().name.to_owned()),
            E::Item(_) => "minecraft:item".into(),
            E::Orb(_) => "minecraft:experience_orb".into(),
            E::Other(i) => self
                .other(i)
                .and_then(|n| n.get("id")?.as_str().map(str::to_owned))
                .or_else(|| self.loose_ent(i).map(|l| l.type_name().to_owned()))
                .unwrap_or_default(),
        }
    }

    pub fn e_pos(&self, e: E) -> [f64; 3] {
        if let Some(c) = self.cart_of(e) {
            return c.pos;
        }
        match e {
            E::Player => self.pos,
            E::Mob(i) => self.mobs.mob_ref_any(i).map_or([0.0; 3], |m| m.pos()),
            E::Item(i) => self.life.drops.iter().find(|d| d.id == i).map_or([0.0; 3], |d| d.pos),
            E::Orb(i) => self.life.orbs.iter().find(|d| d.id == i).map_or([0.0; 3], |d| d.pos),
            E::Other(i) => self
                .other(i)
                .and_then(|n| nbtio::f64s::<3>(n.get("Pos")))
                .or_else(|| self.loose_ent(i).map(Loose::pos))
                .unwrap_or_default(),
            E::OtherPlayer(id) => self.other_player(id).map_or([0.0; 3], |c| c.pos),
        }
    }

    /// Yaw, pitch.
    pub fn ent_rot(&self, e: E) -> [f32; 2] {
        if let Some(c) = self.cart_of(e) {
            return [c.yaw, c.pitch];
        }
        match e {
            E::Player => [self.yaw, self.pitch],
            E::Mob(i) => self.mobs.mob_ref_any(i).map_or([0.0; 2], |m| [m.yaw, m.pitch]),
            E::Item(i) => self.life.drops.iter().find(|d| d.id == i).map_or([0.0; 2], |d| [d.yaw, 0.0]),
            E::Orb(_) => [0.0; 2],
            E::Other(i) => self
                .other(i)
                .and_then(|n| nbtio::f32s::<2>(n.get("Rotation")))
                .or_else(|| self.loose_ent(i).map(Loose::rot))
                .unwrap_or_default(),
            E::OtherPlayer(id) => self.other_player(id).map_or([0.0; 2], |c| [c.yaw, c.pitch]),
        }
    }

    pub fn ent_uuid(&self, e: E) -> u128 {
        if let Some(c) = self.cart_of(e) {
            return c.uuid;
        }
        match e {
            E::Player => self.uuid,
            E::Mob(i) => self.mobs.mob_ref_any(i).map_or(0, |m| m.uuid),
            E::Item(i) => self.life.drops.iter().find(|d| d.id == i).map_or(0, |d| d.uuid),
            E::Orb(i) => self.life.orbs.iter().find(|o| o.id == i).map_or(0, |o| o.uuid),
            E::Other(i) => self
                .other(i)
                .and_then(|n| nbtio::uuid(n.get("UUID")))
                .or_else(|| self.loose_ent(i).map(Loose::uuid))
                .unwrap_or(0),
            E::OtherPlayer(id) => self.other_player(id).map_or(0, |c| c.uuid),
        }
    }

    /// Width, height, eye height (version data, mobs: babies included).
    pub fn ent_dims(&self, e: E) -> [f32; 3] {
        match e {
            E::Player => {
                let (w, h, eye) = self.player_dims();
                [w as f32, h as f32, eye as f32]
            }
            E::OtherPlayer(id) => {
                let (w, h, eye) = self.other_player(id).map_or((0.6, 1.8, 1.62), crate::mobs::guest_dims);
                [w as f32, h as f32, eye as f32]
            }
            E::Mob(i) => self.mobs.mob_ref_any(i).map_or([0.6, 1.8, 1.62], |m| {
                let (w, h) = m.dims_wh();
                [w, h, m.eye_height() as f32]
            }),
            _ => {
                // Armor stand, mannequin: marker, small stand, pose and scale (L10-COMBAT).
                if let E::Other(i) = e
                    && let Some(n) = self.other(i)
                    && let Some(k @ (crate::decoration::DKind::Stand | crate::decoration::DKind::Mannequin)) =
                        crate::decoration::kind_of(n)
                {
                    let (w, h, eye) = self.living_size(n, k == crate::decoration::DKind::Stand);
                    return [w as f32, h as f32, eye as f32];
                }
                self.type_dims(&self.ent_type(e)).unwrap_or([0.25, 0.25, 0.2])
            }
        }
    }

    /// Width, height and eye height of entity type `ty` (version data).
    pub(crate) fn type_dims(&self, ty: &str) -> Option<[f32; 3]> {
        // Through the registry's name index (`RUSTCRAFT_OPT_NAMEINDEX`), not a walk of its entries.
        let i = self.data.entity_types()?.id(ty)?;
        self.data.entity_dims.get(i as usize).map(|d| [d[0], d[1], d[2]])
    }

    pub fn ent_eye_height(&self, e: E) -> f64 {
        f64::from(self.ent_dims(e)[2])
    }

    pub fn e_bbox(&self, e: E) -> rc_physics::Aabb {
        // Painting and frames: box according to direction and size; small stand or marker.
        if let E::Other(i) = e
            && let Some(b) = self.other(i).and_then(|n| self.deco_box(n))
        {
            return b;
        }
        if let E::Other(i) = e
            && let Some(b) = self.loose_ent(i).and_then(Loose::own_box)
        {
            return b;
        }
        // Another player: the box of its pose, at its scale.
        if let E::OtherPlayer(id) = e
            && let Some(c) = self.other_player(id)
        {
            return crate::mobs::guest_box(c);
        }
        let p = self.e_pos(e);
        let [w, h, _] = self.ent_dims(e);
        let hw = f64::from(w) / 2.0;
        rc_physics::Aabb { min: [p[0] - hw, p[1], p[2] - hw], max: [p[0] + hw, p[1] + f64::from(h), p[2] + hw] }
    }

    /// Full NBT of the entity (the writing without identifier + `id`, except the player).
    pub fn ent_nbt(&self, e: E) -> Nbt {
        if let Some(c) = self.cart_of(e) {
            return self.cart_to_nbt(c);
        }
        match e {
            E::Player => {
                let mut n = self.player_nbt();
                nbtio::remove(&mut n, "DataVersion");
                n
            }
            E::Mob(i) => self.mobs.mob_ref_any(i).map_or(Nbt::Compound(Vec::new()), |m| self.mob_nbt_and_riders(m)),
            // L10-ENT: the compound the save writes (one writer for both).
            E::Item(i) => {
                let n = self.life.drops.iter().find(|d| d.id == i).map(|d| self.item_ent_nbt(d));
                self.with_passengers(i, n.unwrap_or(Nbt::Compound(Vec::new())))
            }
            E::Orb(i) => {
                let n = self.life.orbs.iter().find(|o| o.id == i).map(|o| self.orb_ent_nbt(o));
                self.with_passengers(i, n.unwrap_or(Nbt::Compound(Vec::new())))
            }
            E::Other(i) => {
                let own = self.other(i).cloned().or_else(|| self.loose_ent(i).map(|l| self.loose_nbt(l)));
                self.with_passengers(i, own.unwrap_or(Nbt::Compound(Vec::new())))
            }
            // Written from the server's own fields: read with that player installed
            // (`Server::readable_nbt`); here only what its kept data holds.
            E::OtherPlayer(id) => self.other_player(id).map_or(Nbt::Compound(Vec::new()), |c| c.pdata.root.clone()),
        }
    }

    /// What the `nbt` predicate and the text components read of entity `e`; another player is
    /// read with it installed (its data is written from the server's own fields).
    pub(crate) fn readable_nbt(&mut self, e: E) -> Nbt {
        match e {
            E::OtherPlayer(_) => {
                self.on_player(e, |sv| sv.w_nbt(E::Player.into())).unwrap_or_else(|| Nbt::Compound(Vec::new()))
            }
            _ => self.w_nbt(e.into()),
        }
    }

    /// Replaces the NBT of an entity (`data merge`); the player is refused by the caller.
    pub fn ent_set_nbt(&mut self, e: E, n: &Nbt) {
        // `Team` joins the team and is never kept: the scoreboard holds the membership.
        if n.get("Team").is_some() && !matches!(e, E::Player | E::OtherPlayer(_)) {
            self.join_team_of_entity(self.ent_uuid(e), n);
            let mut rest = n.clone();
            nbtio::remove(&mut rest, "Team");
            return self.ent_set_nbt(e, &rest);
        }
        self.rides.disturbed(self.ent_id(e));
        // G5-F06: minecart read back (`load`), identifier and UUID kept.
        if let E::Other(i) = e
            && let Some((k, mut c)) = self.cart_take(i)
        {
            let mut full = n.clone();
            nbtio::set(&mut full, "UUID", nbtio::uuid_nbt(c.uuid));
            nbtio::remove(&mut full, "Passengers");
            if crate::mobs::leash::read(&full).is_none() {
                self.boat_leash_drop(&mut c, false);
            }
            let before = self.cart_non_default(&c);
            c.load(self, &full);
            self.cart_common_data_changed(&mut c, &before);
            self.reread_portal_cooldown(i, &full);
            self.cart_put(k, c);
            return;
        }
        match e {
            E::Player => {
                // Only the player's tags and effects can be modified.
                if let Some(t) = n.get("Tags") {
                    nbtio::set(&mut self.pdata.root, "Tags", t.clone());
                }
            }
            E::OtherPlayer(_) => {
                let _ = self.on_player(e, |sv| sv.ent_set_nbt(E::Player, n));
            }
            E::Mob(i) => {
                if let Some(idx) = self.mobs.index_of(i)
                    && let Some(mut m) = self.mobs.list.take(idx)
                {
                    let before = m.pos();
                    // Reading back keeps the entity's UUID (a provided `UUID` is ignored).
                    let uuid = m.uuid;
                    if crate::mobs::leash::read(n).is_none() {
                        self.leash_drop(&mut m, true, false);
                    }
                    let mut own = n.clone();
                    nbtio::remove(&mut own, "Passengers"); // reading an entity back leaves its riders
                    self.load_mob(&mut m, &own);
                    self.reread_portal_cooldown(i, n);
                    m.uuid = uuid;
                    if let Some(bed) = m.sleeping_in() {
                        self.put_on_bed(&mut m, bed);
                    }
                    if m.pos() != before {
                        m.needs_sync = true;
                    }
                    m.sync_data();
                    self.mobs.list.put(idx, m);
                }
            }
            E::Item(i) => {
                // L10-ENT: read back like the game's load (common part included).
                if let Some(k) = self.life.drops.iter().position(|d| d.id == i) {
                    self.item_modified(k, n);
                }
            }
            E::Orb(i) => {
                if let Some(k) = self.life.orbs.iter().position(|o| o.id == i) {
                    self.orb_modified(k, n); // L10-ENT
                }
            }
            E::Other(i) if self.end_crystal_modified(i, n) || self.loose_modified(i, n) => {}
            E::Other(i) => {
                let mut new = n.clone();
                nbtio::remove(&mut new, "Passengers"); // reading an entity back leaves its riders
                if let Some(o) = self.other(i) {
                    // Identifier and UUID kept (`load` does not change them).
                    for k in ["id", "UUID"] {
                        if let Some(v) = o.get(k).cloned() {
                            nbtio::set(&mut new, k, v);
                        }
                    }
                    // A text display reads its text only when the compound has one; otherwise it
                    // keeps its own (every other field falls back to its default).
                    if new.get("text").is_none()
                        && let Some(t) = o.get("text").cloned()
                    {
                        nbtio::set(&mut new, "text", t);
                    }
                    // The same for the angles of an armor stand and the profile of a mannequin.
                    let kept = match crate::decoration::kind_of(o) {
                        Some(crate::decoration::DKind::Stand) => Some("Pose"),
                        Some(crate::decoration::DKind::Mannequin) => Some("profile"),
                        _ => None,
                    };
                    if let Some(k) = kept
                        && new.get(k).is_none()
                        && let Some(v) = o.get(k).cloned()
                    {
                        nbtio::set(&mut new, k, v);
                    }
                }
                // A display, interaction or marker reads the merged compound like the game.
                self.normalize_kept_on_read(&mut new);
                self.settle_hung(&mut new, self.other(i));
                let old = self.other_mut(i).map(|o| std::mem::replace(o, new.clone()));
                // A frame read with another item: the map it held forgets it.
                if let Some((item, _)) = old.as_ref().and_then(crate::decoration::framed_map_of)
                    && new.get("Item").and_then(crate::player::Stack::from_nbt).as_ref() != Some(&item)
                {
                    self.map_left_frame(&item, i, crate::decoration::block_pos_of(&new));
                }
                // A compound without a UUID takes the one provided.
                if let Some(o) = &old
                    && nbtio::uuid(o.get("UUID")) != nbtio::uuid(new.get("UUID"))
                {
                    self.kept_index.uuid_changed();
                }
                // G5-F05: the reloaded text display resolves its text again (previous one kept
                // on failure); own data of displays and interactions sent when changed.
                if let Some(o) = &old
                    && crate::display::kind_of(o).is_some()
                {
                    let at = nbtio::f64s::<3>(new.get("Pos")).unwrap_or_default();
                    self.display_resolve_text(i, at, o.get("text").cloned());
                    new = self.other(i).cloned().unwrap_or(new);
                }
                self.frame_reread_sound(&new, old.as_ref());
                // The game's reading sets the position: a new `Pos` files it under its new chunk.
                // After the text resolution, so that an entity entering the view is announced
                // with the resolved text, as the game reads the whole compound before showing it.
                let moved = self.refile_kept_entity(i);
                // Left the view (removed) or entered it (announced with its data): nothing more.
                if matches!(moved, KeptEntityMove::SameChunk | KeptEntityMove::InView) {
                    // The clients place it before they read its data, as the tracking tells them
                    // (armor stands and mannequins: their own tracking does).
                    if let Some(old) = &old {
                        self.announce_kept_move(i, old, &new);
                    }
                    self.send_entity_meta_after(i, &new, old.as_ref());
                    if let Some(old) = old.as_ref().filter(|o| crate::decoration::tracked_position(o).is_some()) {
                        self.tell_deco_attributes_changed(i, old);
                    }
                }
                self.drop_interpolation_start(i);
            }
        }
    }

    /// Tags (`Tags`).
    pub fn ent_tags(&self, e: E) -> Vec<String> {
        let n = match e {
            E::Player => self.pdata.root.get("Tags").cloned(),
            E::OtherPlayer(id) => self.other_player(id).and_then(|c| c.pdata.root.get("Tags").cloned()),
            E::Mob(i) => self.mobs.mob_ref_any(i).and_then(|m| m.nbt.as_ref()?.get("Tags").cloned()),
            E::Other(i) => match self.other(i) {
                Some(n) => n.get("Tags").cloned(),
                None => self.loose_ent(i).and_then(|l| l.kept().tags.clone()),
            },
            E::Item(i) => self.life.drops.iter().find(|d| d.id == i).and_then(|d| d.kept.tags.clone()),
            E::Orb(i) => self.life.orbs.iter().find(|o| o.id == i).and_then(|o| o.kept.tags.clone()),
        };
        nbtio::list(n.as_ref()).iter().filter_map(|t| t.as_str().map(str::to_owned)).collect()
    }

    pub fn ent_set_tags(&mut self, e: E, tags: &[String]) {
        let v = Nbt::List(tags.iter().map(|t| Nbt::String(t.clone())).collect());
        match e {
            E::Player => nbtio::set(&mut self.pdata.root, "Tags", v),
            E::Mob(i) => {
                if let Some(m) = self.mobs.get_mut(i) {
                    let n = m.nbt.get_or_insert_with(|| Nbt::Compound(Vec::new()));
                    nbtio::set(n, "Tags", v);
                }
            }
            E::Other(i) => {
                if let Some(o) = self.other_mut(i) {
                    nbtio::set(o, "Tags", v);
                } else if !self.end_crystal_set(i, "Tags", v) {
                    self.loose_set_tags(i, tags);
                }
            }
            E::Item(i) => {
                if let Some(d) = self.life.drops.iter_mut().find(|d| d.id == i) {
                    d.kept.set_tags(tags);
                }
            }
            E::Orb(i) => {
                if let Some(o) = self.life.orbs.iter_mut().find(|o| o.id == i) {
                    o.kept.set_tags(tags);
                }
            }
            E::OtherPlayer(_) => {
                let _ = self.on_player(e, |sv| sv.ent_set_tags(E::Player, tags));
            }
        }
    }

    /// Profile name of a player of the list.
    fn player_name_of(&self, e: E) -> Option<&str> {
        match e {
            E::Player => Some(&self.name),
            E::OtherPlayer(id) => self.other_player(id).map(|c| c.name.as_str()),
            _ => None,
        }
    }

    /// Score holder name: the player's name, otherwise the UUID as text.
    pub fn ent_score_name(&self, e: E) -> String {
        match self.player_name_of(e) {
            Some(name) => name.to_owned(),
            None => nbtio::uuid_text(self.ent_uuid(e)),
        }
    }

    /// Team of an entity: the one of its [`Server::ent_score_name`], without formatting its UUID
    /// (found by UUID); a tamed animal in none takes its owner's.
    pub fn ent_team(&self, e: E) -> Option<&super::scores::Team> {
        match self.player_name_of(e) {
            Some(name) => self.cmd.scores.team_of(name),
            None => {
                let own = self.cmd.scores.team_of_uuid(self.ent_uuid(e));
                let E::Mob(i) = e else { return own };
                own.or_else(|| self.team_of_mob(self.mobs.mob_ref_any(i)?))
            }
        }
    }

    /// Raw name (without style): custom name or translated name of the type.
    pub fn ent_custom_name(&self, e: E) -> Option<Component> {
        let n = match e {
            E::Player | E::OtherPlayer(_) => return None,
            E::Mob(i) => self.mobs.mob_ref_any(i).and_then(|m| m.custom_name.clone()),
            E::Other(i) => match self.other(i) {
                Some(n) => n.get("CustomName").cloned(),
                None => self.loose_ent(i).and_then(|l| l.kept().custom_name.clone()),
            },
            E::Item(i) => self.life.drops.iter().find(|d| d.id == i).and_then(|d| d.kept.custom_name.clone()),
            E::Orb(i) => self.life.orbs.iter().find(|o| o.id == i).and_then(|o| o.kept.custom_name.clone()),
        };
        n.as_ref().and_then(rc_text::from_nbt)
    }

    /// Simple name: player, custom name, carried item, or translated type.
    pub fn ent_name(&self, e: E) -> Component {
        if let Some(name) = self.player_name_of(e) {
            return Component::text(name.to_owned());
        }
        if let Some(c) = self.ent_custom_name(e) {
            return c;
        }
        if let E::Item(i) = e
            && let Some(d) = self.life.drops.iter().find(|d| d.id == i)
        {
            return self.stack_name(&d.stack);
        }
        if let E::Mob(i) = e
            && let Some(name) = self.mobs.mob_ref_any(i).and_then(villager_name)
        {
            return name;
        }
        if let E::Other(i) = e
            && let Some(name) = self.loose_ent(i).and_then(|l| self.falling_name(l))
        {
            return name;
        }
        type_name(&self.ent_type(e))
    }

    /// Name of the falling block `l` (`None`: not one): that of its type with that of its block.
    pub(crate) fn falling_name(&self, l: super::loose_ents::Loose<'_>) -> Option<Component> {
        let super::loose_ents::Loose::Sim(e) = l else { return None };
        let crate::blocks::entities::EntKind::Falling(s) = e.kind else { return None };
        let block = self.data.block_of(s).map_or("minecraft:air", |b| b.name.as_str());
        // A torch, sign, head or banner on a wall has the name of the standing one; not a coral fan.
        let block = if block.ends_with("_wall_fan") { block.to_owned() } else { block.replace("wall_", "") };
        let block = Component::translate(format!("block.{}", block.replace(':', ".")), Vec::new());
        Some(Component::translate("entity.minecraft.falling_block_type", vec![rc_text::Arg::Component(block)]))
    }

    /// Displayed name: team, "entity" hover, insertion (UUID or name),
    /// "/tell" click for a player.
    pub fn ent_display(&self, e: E) -> Component {
        #[cfg(test)]
        DISPLAY_NAMES_BUILT.with(|n| n.set(n.get() + 1));
        let score_name = self.ent_score_name(e);
        let tell = e.is_player().then(|| format!("/tell {score_name} "));
        let team = self.ent_team(e);
        let mut c = Self::named_display(self.ent_name(e), score_name, team, (self.ent_type(e), self.ent_uuid(e)));
        if let Some(tell) = tell {
            super::text::suggest_click(&mut c, tell);
        }
        c
    }

    /// Displayed name of `l`, in its list or out of it for its own tick.
    pub(crate) fn loose_display(&self, l: super::loose_ents::Loose<'_>) -> Component {
        let own = l.kept().custom_name.as_ref().and_then(rc_text::from_nbt).or_else(|| self.falling_name(l));
        self.thing_display(l.type_name(), l.uuid(), own)
    }

    /// Displayed name of the entity `uuid` of type `ty`, neither a player nor a mob; `own`: its
    /// name, when it has another than its type's.
    pub(crate) fn thing_display(&self, ty: &str, uuid: u128, own: Option<Component>) -> Component {
        let team = self.cmd.scores.team_of_uuid(uuid);
        let name = own.unwrap_or_else(|| type_name(ty));
        Self::named_display(name, nbtio::uuid_text(uuid), team, (ty.to_owned(), uuid))
    }

    /// Displayed name of an entity of type `id` from its plain name, its scoreboard name and its
    /// team.
    pub(crate) fn named_display(
        base: Component,
        score_name: String,
        team: Option<&super::scores::Team>,
        (id, uuid): (String, u128),
    ) -> Component {
        let mut c = team.map_or_else(|| base.clone(), |t| t.decorate(base.clone()));
        c.style.hover = Some(std::sync::Arc::new(HoverEvent::Entity { id, uuid, name: Some(base) }));
        // The scoreboard name is the insertion text (player name, or the UUID's text formatted once).
        c.style.insertion = Some(std::sync::Arc::from(score_name));
        c
    }

    pub(crate) fn player_display_name(&self) -> Component {
        self.ent_display(E::Player)
    }

    /// Teleportation of an entity (position, rotation).
    pub fn ent_teleport(&mut self, e: E, pos: [f64; 3], rot: Option<[f32; 2]>) {
        self.ent_move(e, pos, rot, None);
    }

    /// `command`: relative axes of the teleport of a command (`tp`, `spreadplayers`), which the game
    /// sends at once to the clients for the entities they simulate too and for those without
    /// regular updates; the regular tracking then goes on as if nothing had been sent.
    pub(crate) fn ent_move(&mut self, e: E, pos: [f64; 3], rot: Option<[f32; 2]>, command: Option<[bool; 3]>) {
        if let E::Other(i) = e
            && let Some(c) = self.cart_mut(i)
        {
            c.pos = pos;
            c.old_pos = pos;
            c.improved.placed_elsewhere();
            if let Some([y, p]) = rot {
                c.yaw = y;
                c.pitch = p;
            }
            c.needs_sync = true;
            return;
        }
        match e {
            // Dead for long enough to have left the world: moved nowhere.
            E::Player if self.life.vit.removed_after_death() => {}
            E::Player => {
                if let Some([y, p]) = rot {
                    self.yaw = y;
                    self.pitch = p;
                }
                self.teleport_to(pos);
                self.update_tracking();
            }
            E::OtherPlayer(_) => {
                let _ = self.on_player(e, |sv| sv.ent_teleport(E::Player, pos, rot));
            }
            E::Mob(i) => {
                if let Some(m) = self.mobs.get_mut(i) {
                    m.place(pos);
                    m.old = m.pos();
                    m.inside.clear(); // like the game: nothing is swept until arrival
                    if let Some([y, p]) = rot {
                        m.yaw = y;
                        m.pitch = p;
                        m.head_yaw = y;
                        // The body follows by itself, except a shulker's: it never turns.
                        if m.kind != crate::mobs::species::Kind::Shulker {
                            m.body_yaw = y;
                        }
                    }
                    m.needs_sync = true;
                }
            }
            E::Item(i) => {
                if let Some(d) = self.life.drops.iter_mut().find(|d| d.id == i) {
                    d.pos = pos;
                    d.yaw = rot.map_or(d.yaw, |r| r[0]);
                    if let Some(rel) = command {
                        d.vel = kept_axes(d.vel, rel);
                        let (vel, rot, on_ground) = (d.vel, [d.yaw, rot.map_or(0.0, |r| r[1])], d.on_ground);
                        self.announce_still_move(i, pos, vel, rot, on_ground);
                    }
                }
            }
            E::Orb(i) => {
                if let Some(d) = self.life.orbs.iter_mut().find(|d| d.id == i) {
                    d.pos = pos;
                    if let Some(rel) = command {
                        d.vel = kept_axes(d.vel, rel);
                        let (vel, on_ground) = (d.vel, d.on_ground);
                        self.announce_still_move(i, pos, vel, rot.unwrap_or_default(), on_ground);
                    }
                }
            }
            E::Other(i)
                if self.end_crystal_moved(i, pos, rot, command) || self.loose_teleport(i, pos, rot, command) => {}
            E::Other(i) => {
                let mut shown = pos;
                if let Some(mut o) = self.other_mut(i).map(|o| std::mem::replace(o, Nbt::Compound(Vec::new()))) {
                    self.put_kept_at(&mut o, pos);
                    shown = synced_position(&o);
                    if let Some(kept) = self.other_mut(i) {
                        *kept = o;
                    }
                }
                self.kept_rotate(i, rot);
                let moved = self.refile_kept_entity(i);
                if matches!(moved, KeptEntityMove::SameChunk | KeptEntityMove::InView) {
                    self.send_kept_position(i, shown, rot.unwrap_or_else(|| self.ent_rot(e)));
                }
            }
        }
    }

    /// Rotation alone of `e`, which stays where it is (a mob turns with `mob_rotate`): what is
    /// attached to a block keeps it, even where its middle lies in the next one.
    fn ent_rotate(&mut self, e: E, rot: [f32; 2]) {
        match e {
            E::Other(i) if self.kept_entity_slot(i).is_some() => {
                self.kept_rotate(i, Some(rot));
                self.send_kept_position(i, self.other(i).map_or_else(|| self.e_pos(e), synced_position), rot);
            }
            _ => self.ent_teleport(e, self.e_pos(e), Some(rot)),
        }
    }

    /// Writes the rotation of kept entity `i`.
    fn kept_rotate(&mut self, i: i32, rot: Option<[f32; 2]>) {
        let Some([y, p]) = rot else { return };
        if let Some(o) = self.other_mut(i) {
            nbtio::set(o, "Rotation", Nbt::List(vec![Nbt::Float(y), Nbt::Float(p)]));
        }
    }

    /// Tells the clients where kept entity `i` stands. A marker is unknown to
    /// them (G5-F05).
    fn send_kept_position(&self, i: i32, pos: [f64; 3], [yaw, pitch]: [f32; 2]) {
        if self.other(i).is_some_and(|o| !crate::decoration::client_visible(o)) {
            return;
        }
        let _ = self.send(Event::Entity(EntityEvent::Teleport(rc_packets::entity::TeleportEntity {
            id: i,
            pos,
            velocity: [0.0; 3],
            yaw,
            pitch,
            relative: 0,
            on_ground: false,
        })));
    }

    /// Whoever a command teleports stops trading, wherever it lands, and so does every trader it
    /// carries.
    pub(crate) fn teleport_ends_trades(&mut self, e: E) {
        let (mut next, mut trading) = (vec![self.ent_id(e)], Vec::new());
        while let Some(id) = next.pop() {
            let riders = if let Some(m) = self.mobs.get(id) {
                if self.npc_trading(m) {
                    trading.push(id);
                }
                &m.mount.passengers
            } else if let Some(c) = self.cart_ref(id) {
                &c.passengers
            } else {
                continue;
            };
            next.extend(riders.iter().map(|p| p.id()));
        }
        for id in trading {
            if let Some(slot) = self.mob_index(id)
                && let Some(mut m) = self.mobs.list.take(slot)
            {
                self.npc_stop_trading(&mut m);
                self.mobs.list.put(slot, m);
            }
        }
    }

    /// Teleportation by a command (`tp`), like the game: `~`/`^` axes and absent or
    /// relative rotation sent to the player as relative flags (its momentum is kept on those axes, its view
    /// is not realigned), then vertical speed zero and on the ground (except when gliding),
    /// navigation stopped. `rot`: rotation resolved against the source, `None` = unchanged.
    pub fn command_teleport(&mut self, e: E, pos: [f64; 3], rel: [bool; 3], rot: Option<[f32; 2]>, rot_rel: [bool; 2]) {
        use crate::mobs::mth::wrap;
        use rc_packets::play::relative as r;
        if let E::OtherPlayer(_) = e {
            let _ = self.on_player(e, |sv| sv.command_teleport(E::Player, pos, rel, rot, rot_rel));
            return;
        }
        // The relative axes are measured from where the target is, in its bed included.
        let cur = self.e_pos(e);
        let [cy, cp] = self.ent_rot(e);
        if e == E::Player {
            // A command teleport gets a sleeper up, then brings a spectator's camera back.
            self.stop_sleep_in_bed(true, true);
            self.set_camera(None);
            self.player_remove_vehicle(); // No longer a passenger
        } else {
            self.ent_dismounts(e);
        }
        // They are applied from where it then stands, beside the bed.
        let base = self.e_pos(e);
        let [by, bp] = self.ent_rot(e);
        let [ty, tp] = rot.unwrap_or([cy, cp]);
        // Values sent: difference for a relative axis, absolute otherwise (rotations wrapped).
        let sent: [f64; 3] = std::array::from_fn(|k| if rel[k] { pos[k] - cur[k] } else { pos[k] });
        let ry = wrap(if rot_rel[0] { ty - cy } else { ty });
        let rp = wrap(if rot_rel[1] { tp - cp } else { tp });
        let abs: [f64; 3] = std::array::from_fn(|k| if rel[k] { base[k] + sent[k] } else { sent[k] });
        let fy = if rot_rel[0] { by + ry } else { ry };
        let fp = (if rot_rel[1] { bp + rp } else { rp }).clamp(-90.0, 90.0);
        if e == E::Player {
            let mut flags = 0;
            for (k, (p, d)) in [(r::X, r::DELTA_X), (r::Y, r::DELTA_Y), (r::Z, r::DELTA_Z)].into_iter().enumerate() {
                if rel[k] {
                    flags |= p | d;
                }
            }
            if rot_rel[0] {
                flags |= r::YAW;
            }
            if rot_rel[1] {
                flags |= r::PITCH;
            }
            self.yaw = fy;
            self.pitch = fp;
            self.begin_teleport(abs, flags);
            let _ = self.send(Event::Teleport(rc_packets::play::PlayerPosition {
                id: self.teleport_id,
                pos: sent,
                delta: [0.0; 3],
                yaw: ry,
                pitch: rp,
                relative: flags,
            }));
            self.update_tracking();
        } else {
            self.teleport_ends_trades(e);
            self.ent_move(e, abs, Some([fy, fp]), Some(rel));
            self.seat_riders_of(self.ent_id(e));
        }
    }

    /// `rotate <target> <rotation>`: rotation resolved against the source, applied relative or
    /// absolute per component (pitch clamped to ±90); the player only receives a rotation
    /// packet (its speed and position do not move).
    pub fn command_rotate(&mut self, e: E, rot: [f32; 2], rel: [bool; 2]) {
        if let E::OtherPlayer(_) = e {
            let _ = self.on_player(e, |sv| sv.command_rotate(E::Player, rot, rel));
            return;
        }
        let [cy, cp] = self.ent_rot(e);
        let sy = if rel[0] { rot[0] - cy } else { rot[0] };
        let sp = if rel[1] { rot[1] - cp } else { rot[1] };
        let fy = if rel[0] { cy + sy } else { sy };
        let fp = (if rel[1] { cp + sp } else { sp }).clamp(-90.0, 90.0);
        if e == E::Player {
            self.yaw = fy;
            self.pitch = fp;
            let _ =
                self.send(Event::PlayerRotation { yaw: sy, yaw_relative: rel[0], pitch: sp, pitch_relative: rel[1] });
        } else if let E::Mob(i) = e {
            self.mob_rotate(i, fy, fp, false);
        } else {
            self.ent_rotate(e, [fy, fp]);
        }
    }

    /// Rotation alone of a mob (`rotate`, directed look), like the game: yaw, head, pitch and
    /// previous values; the look also aligns the body on the head. Neither the position, nor the
    /// old position, nor the tick's movements (read back by the crossed-block pass), nor the path
    /// move, and nothing is forced at send time: the rotation goes out with the tracking.
    fn mob_rotate(&mut self, i: i32, yaw: f32, pitch: f32, look: bool) {
        let Some(m) = self.mobs.get_mut(i) else { return };
        m.yaw = yaw;
        m.head_yaw = yaw;
        m.pitch = pitch;
        m.pitch_o = pitch;
        // Its look control does not turn it back this tick.
        m.look_forced = true;
        if look {
            m.head_yaw_o = yaw;
            m.body_yaw = yaw;
        }
    }

    /// After a command teleportation: the game restarts from a zero speed and keeps that
    /// of the relative axes (`rel`) only on those, then cancels the vertical and puts the entity on
    /// the ground, except for a living entity gliding; the path of a mob is dropped
    /// (`tp` only: `spreadplayers` keeps it).
    pub fn after_command_teleport(&mut self, e: E, rel: [bool; 3]) {
        if let E::Other(i) = e
            && let Some(c) = self.cart_mut(i)
        {
            c.vel[1] = 0.0;
            zero_absolute(&mut c.vel, rel);
            c.on_ground = true;
            return;
        }
        match e {
            E::Player => {
                zero_absolute(&mut self.mobs.player_vel, rel);
                if !self.proj_player.fall_flying {
                    self.mobs.player_vel[1] = 0.0;
                    self.on_ground = true;
                }
            }
            E::OtherPlayer(_) => {
                let _ = self.on_player(e, |sv| sv.after_command_teleport(E::Player, rel));
            }
            E::Mob(i) => {
                if let Some(m) = self.mobs.get_mut(i) {
                    m.vel[1] = 0.0;
                    zero_absolute(&mut m.vel, rel);
                    m.on_ground = true;
                    m.nav.stop();
                }
            }
            E::Item(i) => {
                if let Some(d) = self.life.drops.iter_mut().find(|d| d.id == i) {
                    d.vel[1] = 0.0;
                    zero_absolute(&mut d.vel, rel);
                    d.on_ground = true;
                }
            }
            E::Orb(i) => {
                if let Some(d) = self.life.orbs.iter_mut().find(|d| d.id == i) {
                    d.vel[1] = 0.0;
                    zero_absolute(&mut d.vel, rel);
                    d.on_ground = true;
                }
            }
            E::Other(i) => {
                if let Some(o) = self.other_mut(i) {
                    if let Some(Nbt::List(m)) = o.get("Motion").cloned()
                        && m.len() == 3
                    {
                        let keep = |k: usize| if rel[k] { m[k].clone() } else { Nbt::Double(0.0) };
                        nbtio::set(o, "Motion", Nbt::List(vec![keep(0), Nbt::Double(0.0), keep(2)]));
                    }
                    nbtio::set(o, "OnGround", Nbt::Byte(1));
                } else {
                    self.loose_after_teleport(i, rel);
                }
            }
        }
    }

    /// Look of an entity towards a point from its feet or its eyes (anchor of the
    /// source); the player receives the look packet (point, or entity and its anchor).
    pub fn command_look_at(&mut self, e: E, from_eyes: bool, t: [f64; 3], entity: Option<(E, bool)>) {
        if let E::OtherPlayer(_) = e {
            let entity = entity.map(|(x, eyes)| (self.seen_from_player(x, e), eyes));
            let _ = self.on_player(e, |sv| sv.command_look_at(E::Player, from_eyes, t, entity));
            return;
        }
        let mut from = self.e_pos(e);
        if from_eyes {
            from[1] += self.ent_eye_height(e);
        }
        let (dx, dy, dz) = (t[0] - from[0], t[1] - from[1], t[2] - from[2]);
        let sd = (dx * dx + dz * dz).sqrt();
        // Degrees like the game: fast arctangent (table), `× 180 / (float)π`, rounded in
        // float.
        use crate::mobs::mth::atan2;
        let deg = |a: f64| (a * 180.0 / f64::from(std::f32::consts::PI)) as f32;
        let pitch = crate::mobs::mth::wrap(-deg(atan2(dy, sd)));
        let yaw = crate::mobs::mth::wrap(deg(atan2(dz, dx)) - 90.0);
        if e == E::Player {
            let entity = entity.map(|(x, eyes)| (self.ent_id(x), eyes));
            let _ = self.send(Event::LookAt { eyes: from_eyes, target: t, entity });
            self.yaw = yaw;
            self.pitch = pitch;
        } else if let E::Mob(i) = e {
            self.mob_rotate(i, yaw, pitch, true);
        } else {
            self.ent_rotate(e, [yaw, pitch]);
        }
    }

    /// `kill`: infinite "generic kill" damage for living entities, removal for the rest.
    pub fn ent_kill(&mut self, e: E) {
        match e {
            // F15: the dragon is removed on the spot (victory of the fight).
            E::Mob(i) if self.end_kill_mob(i) => {}
            E::Player => {
                self.hurt_player_from_command(|sv| sv.hurt("minecraft:generic_kill", f32::MAX));
            }
            E::OtherPlayer(_) => {
                let _ = self.on_player(e, |sv| sv.ent_kill(E::Player));
            }
            E::Mob(i) => {
                if let Some(idx) = self.mobs.index_of(i)
                    && let Some(mut m) = self.mobs.list.take(idx)
                {
                    self.mob_hurt(&mut m, "minecraft:generic_kill", f32::MAX, None, None);
                    self.mobs.list.put(idx, m);
                }
            }
            // Whatever is not alive leaves the world, then its game event goes out.
            E::Item(_) | E::Orb(_) => {
                let pos = self.e_pos(e);
                let item = self.life.drops.iter().find(|d| e == E::Item(d.id));
                let source = item.map_or(Src::Other, |d| self.item_src(d));
                self.remove_ground_entity(e);
                self.killed_event(pos, source);
            }
            // F15: crystal (fight notified).
            E::Other(i) if self.end_kill_other(i) => {}
            E::Other(i) if self.loose_kill(i) => {}
            // G5-F06: minecart killed (the contents drop), removed on the next minecart tick.
            E::Other(i) if self.cart_ref(i).is_some() => {
                if let Some((k, mut c)) = self.cart_take(i) {
                    self.cart_kill(&mut c);
                    self.cart_put(k, c);
                }
            }
            E::Other(i) => {
                let (uuid, pos) = (self.ent_uuid(e), self.e_pos(e));
                self.entity_scores_removed(uuid);
                // A killed frame: the map it held forgets it, like the game's kill of a frame.
                if let Some((item, pos)) = self.other(i).and_then(crate::decoration::framed_map_of) {
                    self.map_left_frame(&item, i, pos);
                }
                // A marker was never announced: no removal either (G5-F05).
                let visible = self.other(i).is_none_or(crate::decoration::client_visible);
                let held_by = self.kept_entity_slot(i);
                // Only the chunk that held it changes (one counter numbers every entity, so no
                // other list holds the identifier): rewriting every entity chunk of the dimension
                // at the next save wrote the same contents again.
                if kill_rewrites_one_chunk() {
                    if let Some((c, k)) = held_by {
                        self.entities.get_mut(&c).expect("slot found above").remove(k);
                        self.life.drop_chunks.insert(c);
                    }
                    #[cfg(test)]
                    assert!(
                        super::kept_entity_index::scan(&self.entities, i).is_none(),
                        "kept compound {i} listed twice"
                    );
                } else {
                    for l in self.entities.values_mut() {
                        l.retain(|(x, _)| *x != i);
                    }
                    self.life.drop_chunks.extend(self.entities.keys().copied().collect::<Vec<_>>());
                }
                self.kept_index.forget(i, uuid);
                self.deco_forget(i);
                if visible {
                    let _ = self.send(Event::Entity(EntityEvent::Remove(vec![i])));
                }
                self.killed_event(pos, Src::Other);
            }
        }
    }

    /// Game event of a killed entity that is not alive.
    fn killed_event(&mut self, pos: [f64; 3], source: Src) {
        self.game_event_src("minecraft:entity_die", pos, Some(source), None);
    }

    /// Alive in the sense of the `@e` selectors.
    pub fn e_alive(&self, e: E) -> bool {
        match e {
            E::Player => !self.life.vit.dead,
            E::OtherPlayer(id) => self.other_player(id).is_some_and(|c| !c.vit.dead),
            _ => self.ent_exists(e),
        }
    }

    /// Living entity: player, mobs, others according to their NBT.
    pub fn ent_is_living(&self, e: E) -> bool {
        match e {
            E::Player | E::OtherPlayer(_) | E::Mob(_) => true,
            E::Item(_) | E::Orb(_) => false,
            // Living by its type (the game's rule; an armor stand read from an old compound may
            // lack its living fields), otherwise by its health.
            E::Other(i) => {
                matches!(self.ent_type(e).as_str(), "minecraft:armor_stand" | "minecraft:mannequin")
                    || self.other(i).is_some_and(|n| n.get("Health").is_some())
            }
        }
    }

    /// Entity from its UUID: the first of [`Server::all_ents`] carrying it (the player, then the
    /// smallest identifier). Looked up family by family through the indexes, without listing and
    /// sorting every entity (`RUSTCRAFT_OPT_MOBINDEX=0`: [`Server::ent_by_uuid_reference`]).
    pub fn ent_by_uuid(&self, u: u128) -> Option<E> {
        if !crate::mobs::index::on() {
            return self.ent_by_uuid_reference(u);
        }
        let found = self.ent_by_uuid_direct(u);
        #[cfg(test)]
        if crate::mobs::index::verify() {
            assert_eq!(found, self.ent_by_uuid_reference(u), "entity by UUID {u:x}");
        }
        found
    }

    /// Old path (and test reference): every living entity listed and sorted, then the first
    /// carrying `u`.
    pub(crate) fn ent_by_uuid_reference(&self, u: u128) -> Option<E> {
        self.all_ents().into_iter().find(|e| self.ent_uuid(*e) == u).or_else(|| self.living_other_player_with_uuid(u))
    }

    /// Another living player of the list whose profile is `u` (a LAN player stands in the world
    /// like the installed one).
    fn living_other_player_with_uuid(&self, u: u128) -> Option<E> {
        let e = self.player_with_uuid(u).filter(|e| *e != E::Player)?;
        self.e_alive(e).then_some(e)
    }

    fn ent_by_uuid_direct(&self, u: u128) -> Option<E> {
        // Many kept compounds have no UUID (read as 0) and the mob index never records 0.
        if u == 0 {
            return self.ent_by_uuid_reference(u);
        }
        if !self.life.vit.dead && self.uuid == u {
            return Some(E::Player);
        }
        // Smallest identifier over the families; on a tie the earlier family, like the stable
        // sort of `all_ents` (families pushed in this order).
        let mut best: Option<(i32, E)> = None;
        let mut offer = |id: i32, e: E| {
            if best.is_none_or(|(b, _)| id < b) {
                best = Some((id, e));
            }
        };
        if let Some(m) = self.mobs.alive_with_uuid(u) {
            offer(m.id, E::Mob(m.id));
        }
        for d in self.life.drops.iter().filter(|d| d.uuid == u && !d.is_removed()) {
            offer(d.id, E::Item(d.id));
        }
        for o in self.life.orbs.iter().filter(|o| o.uuid == u && !o.is_removed()) {
            offer(o.id, E::Orb(o.id));
        }
        if let Some(id) = self.kept_index.find_uuid(&self.entities, u) {
            offer(id, E::Other(id));
        }
        for (id, n) in &self.mobs.end.snapshots {
            if nbtio::uuid(n.get("UUID")) == Some(u) {
                offer(*id, E::Other(*id));
            }
        }
        for c in self.carts.list.iter().flatten().filter(|c| !c.removed && c.uuid == u) {
            offer(c.id, E::Other(c.id));
        }
        for l in self.entity_lists().loose().filter(|l| l.uuid() == u) {
            offer(l.id(), E::Other(l.id()));
        }
        // Another player only after the world's entities, like the reference path.
        best.map(|(_, e)| e).or_else(|| self.living_other_player_with_uuid(u))
    }

    /// Name of a stack (custom name or item name).
    pub fn stack_name(&self, s: &crate::player::Stack) -> Component {
        if let Some(n) = crate::items::component(s, "minecraft:custom_name").and_then(rc_text::from_nbt) {
            return n;
        }
        if let Some(n) = crate::items::component(s, "minecraft:item_name").and_then(rc_text::from_nbt) {
            return n;
        }
        // The item's first registry entry through the name index; an index past the item table
        // finds nothing, as the former walk of both lists side by side did.
        let key = self
            .data
            .items()
            .and_then(|r| r.id(&s.id))
            .and_then(|i| self.data.items.get(i as usize))
            .map(|i| i.name_key.clone())
            .unwrap_or_else(|| format!("item.{}", s.id.replace(':', ".")));
        Component::translate(key, Vec::new())
    }
}

impl crate::mobs::Mobs {
    /// Mob from its network identifier: the first slot carrying it, dead mobs included, like the
    /// former scan of the list, through the identifier index (`RUSTCRAFT_OPT_MOBINDEX=0`: the scan).
    pub fn mob_ref_any(&self, id: i32) -> Option<&crate::mobs::mob::Mob> {
        self.get(id)
    }

    /// Living mob carrying UUID `u` with the smallest identifier: the first one `all_ents` lists.
    /// Through the UUID index while no UUID repeats in the list (at most one slot then carries
    /// `u`); otherwise every mob is looked at.
    fn alive_with_uuid(&self, u: u128) -> Option<&crate::mobs::mob::Mob> {
        if self.index.unique_uuids() {
            return self.find_uuid_where(u, crate::mobs::mob::Mob::alive);
        }
        self.list.iter().filter(|m| m.uuid == u && m.alive()).min_by_key(|m| m.id)
    }
}

/// Name of a villager without one of its own, that of its trade (`None`: not a villager).
pub(crate) fn villager_name(m: &crate::mobs::mob::Mob) -> Option<Component> {
    (m.kind == crate::mobs::species::Kind::Villager).then(|| {
        let trade = crate::mobs::variants::PROFESSIONS.get(m.villager[1] as usize).copied().unwrap_or("none");
        Component::translate(format!("entity.minecraft.villager.{trade}"), Vec::new())
    })
}

/// Translated name of an entity type.
pub(crate) fn type_name(ty: &str) -> Component {
    Component::translate(format!("entity.{}", ty.replace(':', ".")), Vec::new())
}

/// `kill` of a kept compound marks only the chunk that held it for the next save
/// (`RUSTCRAFT_OPT_KILL_REWRITES_ONE_CHUNK=0`: every entity chunk of the dimension, the former way).
fn kill_rewrites_one_chunk() -> bool {
    #[cfg(test)]
    if let Some(on) = TEST_KILL_REWRITES_ONE_CHUNK.with(std::cell::Cell::get) {
        return on;
    }
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    crate::generation::opt_switch(&ON, "RUSTCRAFT_OPT_KILL_REWRITES_ONE_CHUNK", true)
}

#[cfg(test)]
thread_local! {
    /// Tests: [`kill_rewrites_one_chunk`] forced on this thread (both paths compared).
    pub(crate) static TEST_KILL_REWRITES_ONE_CHUNK: std::cell::Cell<Option<bool>> =
        const { std::cell::Cell::new(None) };
}

/// What [`Server::refile_kept_entity`] did, for a caller that sends the move itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum KeptEntityMove {
    /// Still filed under the same chunk (or a destination never read).
    SameChunk,
    /// Moved between two chunks the clients were sent: they follow the move.
    InView,
    /// Moved between chunks the clients do not see, or a marker (never shown) leaving or
    /// entering their view.
    OutOfView,
    /// Left or entered the clients' view: removal or announcement already sent.
    ViewChanged,
}

/// Resets the horizontal speed of the absolute axes of a command teleportation.
fn zero_absolute(vel: &mut [f64; 3], rel: [bool; 3]) {
    for k in [0, 2] {
        if !rel[k] {
            vel[k] = 0.0;
        }
    }
}

#[cfg(test)]
mod entity_access_tests {
    use super::*;
    use crate::blocks::probe::Probe;

    fn cmd(p: &mut Probe, text: &str) {
        let src = p.s.server_source();
        assert!(p.s.perform(src, text).0, "command refused: {text}");
    }

    /// The first entity of type `ty` the commands list.
    fn first_of(p: &Probe, ty: &str) -> E {
        p.s.all_ents().into_iter().find(|e| p.s.ent_type(*e) == ty).unwrap_or_else(|| panic!("no {ty}"))
    }

    /// An effect of amplifier 200 is saved as a byte and read back unsigned. Before: read back
    /// as -56.
    #[test]
    fn effect_amplifier_above_127_survives_its_compound() {
        let e = crate::effects::Inst::new("minecraft:speed", 40, 200);
        assert_eq!(crate::effects::Inst::from_nbt(&e.to_nbt()), Some(e));
    }

    /// An item and an orb killed during the entity walk (a command block minecart's command)
    /// keep their slots until the walk ends, but no selector nor UUID finds them any more.
    /// Before: `execute if entity @e[type=item]` still found the killed item.
    #[test]
    fn items_and_orbs_killed_during_the_entity_walk_are_no_longer_found() {
        let (mut p, _dir) = crate::other_dimension_send_tests::new_world("walk-kill");
        cmd(&mut p, "summon minecraft:item 0.5 -60 0.5 {Item:{id:\"minecraft:stone\",count:1}}");
        cmd(&mut p, "summon minecraft:experience_orb 0.5 -60 0.5 {Value:3}");
        let (item, orb) = (first_of(&p, "minecraft:item"), first_of(&p, "minecraft:experience_orb"));
        let own = p.s.walk_begin();
        assert!(own, "a walk was already in progress");
        cmd(&mut p, "kill @e[type=minecraft:item]");
        cmd(&mut p, "kill @e[type=minecraft:experience_orb]");
        for ty in ["minecraft:item", "minecraft:experience_orb"] {
            let src = p.s.server_source();
            assert!(!p.s.perform(src, &format!("execute if entity @e[type={ty}]")).0, "killed {ty} still found");
        }
        for e in [item, orb] {
            assert!(!p.s.all_ents().contains(&e), "{e:?} still listed");
            assert_eq!(p.s.ent_by_uuid(p.s.ent_uuid(e)), None, "{e:?} still found by UUID");
        }
        p.s.walk_end(own);
    }

    /// `tp` puts an orb in flight on the ground, like every entity the game teleports. Before:
    /// its compound still said `OnGround:0b`.
    #[test]
    fn a_teleported_orb_stands_on_the_ground() {
        let (mut p, _dir) = crate::other_dimension_send_tests::new_world("orb-tp");
        cmd(&mut p, "summon minecraft:experience_orb 0.5 -50 0.5 {Value:3,Motion:[0.0d,0.3d,0.0d]}");
        let orb = first_of(&p, "minecraft:experience_orb");
        assert_eq!(nbtio::int(&p.s.ent_nbt(orb), "OnGround"), Some(0), "orb on the ground before the jump");
        cmd(&mut p, "tp @e[type=minecraft:experience_orb] 2.5 -50 2.5");
        assert_eq!(nbtio::int(&p.s.ent_nbt(orb), "OnGround"), Some(1));
    }

    /// A marker carrying a guest's UUID: the indexed search finds the marker, as the reference
    /// search does (the world's entities, then the other players). Before: the guest.
    #[test]
    fn uuid_search_prefers_the_world_entities_to_a_guest() {
        let (mut p, _dir) = crate::other_dimension_send_tests::new_world("uuid-guest");
        let u = rc_client::offline_uuid("Guest");
        let [a, b, c, d] = [96, 64, 32, 0].map(|k| (u >> k) as u32 as i32);
        // Before the guest joins: `summon` refuses the UUID of a player of the world.
        cmd(&mut p, &format!("summon minecraft:marker 0.5 -60 0.5 {{UUID:[I;{a},{b},{c},{d}]}}"));
        let _keep = crate::mobs::tests_spawn_paths::add_guest_with_packets(&mut p.s, "Guest", [6.5, -60.0, 0.5]);
        let marker = first_of(&p, "minecraft:marker");
        assert_eq!(p.s.ent_uuid(marker), u, "marker UUID");
        assert_eq!(p.s.ent_by_uuid_reference(u), Some(marker));
        assert_eq!(p.s.ent_by_uuid_direct(u), Some(marker));
    }
}
