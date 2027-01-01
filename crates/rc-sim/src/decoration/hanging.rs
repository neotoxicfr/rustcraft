//! Paintings and frames: placement by the item, survival (support, collisions, attached
//! neighbours), breaking, item placed and rotated in a frame.

use rc_physics::Aabb;
use rc_proto::nbt::Nbt;
use rc_packets::entity::Meta;

use super::{
    DKind, Use, base_fields, block_pos_of, dbl, dir_2d, dir_3d, flag, floor_pos, frame_box, kind_of, named,
    painting_box, put_after, value_2d,
};
use crate::blocks::{Dir, Kind, P, rel};
use crate::mobs::mob::Ent;
use crate::nbtio::{self, int};
use crate::player::Stack;
use crate::server::Server;

/// Item of the frame carrying a map (map identifier component).
pub(super) fn has_map(e: &Nbt) -> bool {
    e.get("Item").and_then(|i| i.get("components")).and_then(|c| c.get("minecraft:map_id")).is_some()
}

/// The map a frame's compound holds and the frame's block (`None`: not a frame, or no map).
pub(crate) fn framed_map_of(e: &Nbt) -> Option<(Stack, P)> {
    if !kind_of(e).is_some_and(DKind::frame) || !has_map(e) {
        return None;
    }
    Some((e.get("Item").and_then(Stack::from_nbt)?, block_pos_of(e)))
}

/// The kind of a frame's compound that holds an item (`None`: empty frame, other entity).
fn garnished_frame(e: &Nbt) -> Option<DKind> {
    kind_of(e).filter(|k| k.frame() && e.get("Item").is_some_and(Stack::readable))
}

fn center(b: &Aabb) -> [f64; 3] {
    std::array::from_fn(|i| (b.min[i] + b.max[i]) / 2.0)
}

impl Server {
    /// Attachment block and direction (painting: 2D `facing`, south by default; frame: 3D `Facing`,
    /// down by default).
    pub(super) fn hang_place(&self, k: DKind, e: &Nbt) -> (P, Dir) {
        let d = if k == DKind::Painting {
            int(e, "facing").map_or(Dir::South, dir_2d)
        } else {
            int(e, "Facing").map_or(Dir::Down, dir_3d)
        };
        (block_pos_of(e), d)
    }

    /// The compound `e` of a frame or a painting placed (`old`: its former one) as the game holds it:
    /// on its block, whatever its `Pos` says within 16 blocks of it. Other entities are left alone.
    pub(crate) fn settle_hung(&self, e: &mut Nbt, old: Option<&Nbt>) {
        if !kind_of(e).is_some_and(DKind::hanging) {
            return;
        }
        // One kept without its block: the one it hangs on until then.
        if e.get("block_pos").is_none()
            && let Some(old) = old.filter(|o| o.get("block_pos").is_none())
        {
            nbtio::set(e, "block_pos", Nbt::IntArray(block_pos_of(old).to_vec()));
        }
        let block = block_pos_of(e);
        nbtio::set(e, "block_pos", Nbt::IntArray(block.to_vec()));
        if let Some(b) = self.deco_box(e) {
            nbtio::set(e, "Pos", dbl(center(&b)));
        }
    }

    /// The compound `e` put at `pos`: what is attached to a block now is to the one of `pos`, a frame
    /// or a painting back against its side, a knot in its middle; a cushion lies at `pos` itself.
    pub(crate) fn put_kept_at(&self, e: &mut Nbt, pos: [f64; 3]) {
        nbtio::set(e, "Pos", dbl(pos));
        let Some(k) = kind_of(e).filter(|k| k.attached()) else { return };
        let block = floor_pos(pos);
        nbtio::set(e, "block_pos", Nbt::IntArray(block.to_vec()));
        if k == DKind::Knot {
            let [x, y, z] = block.map(f64::from);
            nbtio::set(e, "Pos", dbl([x + 0.5, y + 0.375, z + 0.5]));
        }
        self.settle_hung(e, None);
    }

    /// Painting variants as synchronised with the clients: the pack stack's, in identifier order
    /// (a data pack's own variants included).
    fn painting_entries(&self) -> &[String] {
        self.regs.entries("minecraft:painting_variant")
    }

    /// Position of variant `name` among them (a name without namespace is the game's).
    fn painting_index(&self, name: &str) -> Option<usize> {
        let (ns, path) = name.split_once(':').unwrap_or(("minecraft", name));
        self.painting_entries().iter().position(|n| n.split_once(':') == Some((ns, path)))
    }

    pub(super) fn painting_variant_index(&self, e: &Nbt) -> Option<usize> {
        self.painting_index(e.get("variant").and_then(Nbt::as_str)?)
    }

    /// Width and height of a variant (blocks), read from its definition on the pack stack; the
    /// game's extracted table backs up an unreadable one.
    pub(crate) fn variant_size(&self, name: &str) -> Option<(i32, i32)> {
        if let Some(size) = self.painting_index(name).and_then(|i| self.regs.painting_sizes.get(i).copied().flatten()) {
            return Some(size);
        }
        let short = name.trim_start_matches("minecraft:");
        self.data
            .creative
            .paintings
            .iter()
            .find(|(n, _, _)| n.trim_start_matches("minecraft:") == short)
            .map(|&(_, w, h)| (i32::from(w), i32::from(h)))
    }

    /// Size of the painting; without a readable variant, the first of the registry (default value).
    pub(super) fn painting_size(&self, e: &Nbt) -> (i32, i32) {
        let name = e
            .get("variant")
            .and_then(Nbt::as_str)
            .or_else(|| self.painting_entries().first().map(String::as_str))
            .unwrap_or_default();
        self.variant_size(name).unwrap_or((1, 1))
    }

    /// Box of a painting or frame colliding with a block.
    fn box_hits_blocks(&self, b: &Aabb) -> bool {
        let mut boxes = Vec::new();
        rc_physics::collide::collect(&self.world(), b, &mut boxes);
        boxes.iter().any(|s| s.intersects(b))
    }

    /// A painting or a frame may be hung there: where it holds, and not across the border, which
    /// counts only close to it and from the inside. One already hung no longer minds the border.
    fn hang_can_be_placed(&self, k: DKind, e: &Nbt) -> bool {
        let (pos, d) = self.hang_place(k, e);
        let b = if k == DKind::Painting {
            let (w, h) = self.painting_size(e);
            painting_box(pos, d, w, h)
        } else {
            frame_box(pos, d, false)
        };
        let mut boxes = Vec::new();
        if let Some(border) = rc_physics::World::border(&self.world()) {
            let [x, _, z] = center(&b);
            border.collision([x, z], &b, &mut boxes);
        }
        !boxes.iter().any(|s| s.intersects(&b)) && self.hang_survives(-1, k, e)
    }

    /// All blocks of the support area are full or diodes.
    fn supported(&self, b: &Aabb) -> bool {
        let lo = b.min.map(|v| v.floor() as i32);
        let hi = b.max.map(|v| v.floor() as i32);
        let v = self.view();
        for y in lo[1]..=hi[1] {
            for z in lo[2]..=hi[2] {
                for x in lo[0]..=hi[0] {
                    let s = self.get([x, y, z]);
                    if !(v.legacy_solid(s) || matches!(v.kind(s), Kind::Repeater | Kind::Comparator)) {
                        return false;
                    }
                }
            }
        }
        true
    }

    /// No other attached item in the box: neither of the same direction, nor (except
    /// `same_type_ok`) of the same kind.
    fn hang_coexist(&self, id: i32, k: DKind, d: Dir, pop: &Aabb, same_type_ok: bool) -> bool {
        // Chunks with a 2-block margin, as far as the game looks for entities around a box: one
        // larger than that, centred in a neighbouring chunk, is missed there too (kept).
        let c0 = ((pop.min[0] - 2.0).floor() as i32) >> 4;
        let c1 = ((pop.max[0] + 2.0).floor() as i32) >> 4;
        let z0 = ((pop.min[2] - 2.0).floor() as i32) >> 4;
        let z1 = ((pop.max[2] + 2.0).floor() as i32) >> 4;
        for cx in c0..=c1 {
            for cz in z0..=z1 {
                let Some(list) = self.entities.get(&(cx, cz)) else { continue };
                for (oid, o) in list {
                    let Some(ok) = kind_of(o).filter(|k| k.hanging()) else { continue };
                    if *oid == id {
                        continue;
                    }
                    let od = self.hang_place(ok, o).1;
                    if !((!same_type_ok && ok == k) || od == d) {
                        continue;
                    }
                    if self.deco_box(o).is_some_and(|b| b.intersects(pop)) {
                        return false;
                    }
                }
            }
        }
        true
    }

    /// `survives` of a painting or a frame.
    pub(super) fn hang_survives(&self, id: i32, k: DKind, e: &Nbt) -> bool {
        let (pos, d) = self.hang_place(k, e);
        if k == DKind::Painting {
            let (w, h) = self.painting_size(e);
            let b = painting_box(pos, d, w, h);
            if self.box_hits_blocks(&b) {
                return false;
            }
            // Support area: box moved back half a block into the wall, trimmed by 1e-7.
            let s = d.step().map(|v| f64::from(v as f32 * -0.5f32));
            let sup = b.offset(s[0], s[1], s[2]).deflate(1.0e-7);
            return self.supported(&sup) && self.hang_coexist(id, k, d, &b, false);
        }
        if flag(e, "Fixed") {
            return true;
        }
        let pop = frame_box(pos, d, false);
        if self.box_hits_blocks(&pop) {
            return false;
        }
        let s = self.get(rel(pos, d.opposite()));
        let v = self.view();
        let ok = v.legacy_solid(s) || (d.horizontal() && matches!(v.kind(s), Kind::Repeater | Kind::Comparator));
        ok && self.hang_coexist(id, k, d, &pop, true)
    }

    /// Compound of a new painting or frame attached at `pos`, face `d`.
    fn hang_nbt(&self, k: DKind, pos: P, d: Dir, variant: Option<&str>, uuid: u128) -> Nbt {
        let b = match k {
            DKind::Painting => {
                let (w, h) = variant.and_then(|v| self.variant_size(v)).unwrap_or((1, 1));
                painting_box(pos, d, w, h)
            }
            _ => frame_box(pos, d, false),
        };
        // Rotation: painting and wall frame turned towards the face; frame on the ground or ceiling
        // lying down (pitch ∓90).
        let (yaw, pitch) = if d.horizontal() {
            (value_2d(d) as f32 * 90.0, 0.0f32)
        } else {
            (0.0, if d == Dir::Up { -90.0 } else { 90.0 })
        };
        let mut f = base_fields(k, center(&b), yaw, pitch, uuid);
        if k == DKind::Painting {
            // Game order: direction, attachment block, variant.
            f.push(("facing".into(), Nbt::Byte(value_2d(d) as i8)));
            f.push(("block_pos".into(), Nbt::IntArray(pos.to_vec())));
            if let Some(v) = variant {
                f.push(("variant".into(), Nbt::String(v.to_owned())));
            }
        } else {
            f.push(("block_pos".into(), Nbt::IntArray(pos.to_vec())));
            f.push(("ItemRotation".into(), Nbt::Byte(0)));
            f.push(("ItemDropChance".into(), Nbt::Float(1.0)));
            f.push(("Facing".into(), Nbt::Byte(d as i8)));
            f.push(("Invisible".into(), Nbt::Byte(0)));
            f.push(("Fixed".into(), Nbt::Byte(0)));
        }
        Nbt::Compound(f)
    }

    /// The placement of an attached entity (painting, frame, glow frame); `None` if the item is
    /// not one.
    pub(crate) fn hanging_use_on(&mut self, slot: usize, st: &Stack, clicked: P, face: Dir) -> Option<Use> {
        let k = match st.id.as_str() {
            "minecraft:painting" => DKind::Painting,
            "minecraft:item_frame" => DKind::Frame,
            "minecraft:glow_item_frame" => DKind::GlowFrame,
            _ => return None,
        };
        let pos = rel(clicked, face);
        // Painting on a wall only; frame within the world height.
        let may = if k == DKind::Painting { face.horizontal() } else { self.in_build_height(pos[1]) };
        if !may {
            return Some(Use::Fail);
        }
        let mut e = if k == DKind::Painting {
            // Placeable variants that hold, then the largest ones, draw.
            let placeable: Vec<String> = self
                .painting_entries()
                .iter()
                .filter(|n| self.p_tag("minecraft:painting_variant", "minecraft:placeable", n))
                .cloned()
                .collect();
            if placeable.is_empty() {
                return Some(Use::Consume);
            }
            let fits: Vec<(String, i32)> = placeable
                .into_iter()
                .filter_map(|v| {
                    let n = self.hang_nbt(k, pos, face, Some(&v), 0);
                    let (w, h) = self.variant_size(&v)?;
                    self.hang_can_be_placed(k, &n).then_some((v, w * h))
                })
                .collect();
            let Some(max) = fits.iter().map(|f| f.1).max() else { return Some(Use::Consume) };
            let best: Vec<&String> = fits.iter().filter(|f| f.1 == max).map(|f| &f.0).collect();
            let pick = best[self.life.rng.next_int_bound(best.len() as i32) as usize].clone();
            let u = self.deco_uuid();
            self.hang_nbt(k, pos, face, Some(&pick), u)
        } else {
            let u = self.deco_uuid();
            self.hang_nbt(k, pos, face, None, u)
        };
        // Stack settings: name, variant, entity data.
        self.apply_stack_config(&mut e, st);
        self.frame_read_sound(&e);
        if k == DKind::Painting && let Some(v) = crate::items::component(st, "minecraft:painting/variant") {
            if let Some(v) = v.as_str() {
                nbtio::set(&mut e, "variant", Nbt::String(v.to_owned()));
            }
            let (w, h) = self.painting_size(&e);
            let b = painting_box(pos, face, w, h);
            nbtio::set(&mut e, "Pos", dbl(center(&b)));
        }
        if !self.hang_can_be_placed(k, &e) {
            return Some(Use::Consume);
        }
        let sound = match k {
            DKind::Painting => "minecraft:entity.painting.place",
            DKind::Frame => "minecraft:entity.item_frame.place",
            _ => "minecraft:entity.glow_item_frame.place",
        };
        self.deco_sound(&e, sound, 6, 1.0, 1.0);
        let at = nbtio::f64s::<3>(e.get("Pos")).unwrap_or_default();
        self.game_event_at("minecraft:entity_place", at, Some(Ent::Player));
        self.deco_spawn(e);
        self.consume_held(slot);
        Some(Use::Success)
    }

    /// Custom name and entity data of the stack.
    pub(super) fn apply_stack_config(&self, e: &mut Nbt, st: &Stack) {
        if let Some(n) = crate::items::component(st, "minecraft:custom_name") {
            put_after(e, "UUID", "CustomName", n.clone());
        }
        if let Some(d) = crate::items::component(st, "minecraft:entity_data")
            && let (Some(named), Some(own)) = (d.get("id").and_then(Nbt::as_str), e.get("id").and_then(Nbt::as_str))
            && crate::resource_id::id_eq(named, own)
        {
            let uuid = e.get("UUID").cloned();
            let mut add = d.clone();
            nbtio::remove(&mut add, "id");
            crate::commands::cmds_data::merge(e, &add);
            match uuid {
                Some(u) => nbtio::set(e, "UUID", u),
                None => nbtio::remove(e, "UUID"),
            }
        }
    }

    /// Hit by a player on an attached entity (from a player attack).
    pub(super) fn attached_hurt_by_player(&mut self, id: i32, k: DKind, e: &Nbt) {
        if !self.attached_hurt(id, k, e, "minecraft:player_attack", Some(Ent::Player)) {
            self.world_sound("minecraft:entity.player.attack.nodamage", 7, self.pos, 1.0, 1.0);
        }
    }

    /// The damage an attached entity takes on the server side from a source of type `ty` whose
    /// author is `by`; true if it landed. A frame holding an item drops the item alone (unless
    /// the damage is an explosion); anything else breaks and drops its item. A cushion refuses
    /// a player author who may not build there.
    pub(super) fn attached_hurt(&mut self, id: i32, k: DKind, e: &Nbt, ty: &str, by: Option<Ent>) -> bool {
        if k.frame() {
            return self.frame_hurt(id, k, e, ty, by);
        }
        if k == DKind::Cushion
            && by == Some(Ent::Player)
            && (matches!(self.game_mode, 2 | 3) || !self.may_interact(self.attached_pos(k, e)))
        {
            return false;
        }
        self.attached_break(id, k, e, ty, by)
    }

    /// The hit common to the attached entities: refused when invulnerable, or to a mob author
    /// without the `mob_griefing` rule; otherwise the entity dies and drops its item.
    fn attached_break(&mut self, id: i32, k: DKind, e: &Nbt, ty: &str, by: Option<Ent>) -> bool {
        if self.deco_refuses_hit(k, e, ty, by) {
            return false;
        }
        if matches!(by, Some(Ent::Mob(_))) && !self.rule("minecraft:mob_griefing", true) {
            return false;
        }
        self.attached_kill_by(id, e, by)
    }

    /// Death of an attached entity and its loot (`kill` then dropping an item),
    /// attributed to `by` (no attacker: the entity itself).
    pub(super) fn attached_kill_by(&mut self, id: i32, e: &Nbt, by: Option<Ent>) -> bool {
        let at = nbtio::f64s::<3>(e.get("Pos")).unwrap_or_default();
        // A killed frame: the map it held forgets it first, whatever the drops.
        self.frame_map_forgotten(id, e);
        self.deco_remove(id);
        let src = crate::mobs::recent::vibration::Src::Broken { by, stand: false };
        self.game_event_src("minecraft:entity_die", at, Some(src), None);
        self.deco_drop_item(e, by);
        true
    }

    /// The damage taken by a frame on the server side (source of type `ty`, author `by`).
    fn frame_hurt(&mut self, id: i32, k: DKind, e: &Nbt, ty: &str, by: Option<Ent>) -> bool {
        let creative = by == Some(Ent::Player) && self.game_mode == 1;
        if flag(e, "Fixed") {
            // Fixed: only a creative player or damage that bypasses invulnerability breaks it;
            // neither item nor frame drops.
            let allowed = creative || self.dmg_tag(ty, "minecraft:bypasses_invulnerability");
            return allowed && self.attached_break(id, k, e, ty, by);
        }
        if self.deco_refuses_hit(k, e, ty, by) {
            return false;
        }
        let item = e.get("Item").and_then(Stack::from_nbt);
        let Some(item) = item.filter(|_| !self.dmg_tag(ty, "minecraft:is_explosion")) else {
            return self.attached_break(id, k, e, ty, by);
        };
        // Item present: it drops alone, the frame stays. Its map forgets the frame, except with
        // the drops off (the game then forgets it only when nobody caused the drop).
        self.deco_edit(id, |n| nbtio::remove(n, "Item"));
        self.deco_data(id, vec![(9, Meta::Item(None))]);
        if self.rule("minecraft:entity_drops", true) || by.is_none() {
            self.frame_map_forgotten(id, e);
        }
        self.frame_drop_contents(e, Some(item), false, creative);
        let at = nbtio::f64s::<3>(e.get("Pos")).unwrap_or_default();
        self.game_event_at("minecraft:block_change", at, by);
        let s = if k == DKind::GlowFrame {
            "minecraft:entity.glow_item_frame.remove_item"
        } else {
            "minecraft:entity.item_frame.remove_item"
        };
        self.deco_sound(e, s, 6, 1.0, 1.0);
        true
    }

    /// Frame `id` (compound `e`) killed, unhooked or emptied: the map it held, if any, forgets it.
    pub(super) fn frame_map_forgotten(&mut self, id: i32, e: &Nbt) {
        if let Some((item, pos)) = framed_map_of(e) {
            self.map_left_frame(&item, id, pos);
        }
    }

    /// Break sound, frame and item dropped.
    pub(super) fn frame_broken(&mut self, k: DKind, e: &Nbt, by: Option<Ent>) {
        let creative = by == Some(Ent::Player) && self.game_mode == 1;
        let s = if k == DKind::GlowFrame { "minecraft:entity.glow_item_frame.break" } else { "minecraft:entity.item_frame.break" };
        self.deco_sound(e, s, 6, 1.0, 1.0);
        let item = e.get("Item").and_then(Stack::from_nbt);
        self.frame_drop_contents(e, item, true, creative);
        let at = nbtio::f64s::<3>(e.get("Pos")).unwrap_or_default();
        self.game_event_at("minecraft:block_change", at, by);
    }

    /// Loot of a non-fixed frame.
    fn frame_drop_contents(&mut self, e: &Nbt, item: Option<Stack>, with_frame: bool, creative: bool) {
        if flag(e, "Fixed") {
            return;
        }
        // Item emptied: comparators notified, even without loot.
        let k = kind_of(e).unwrap_or(DKind::Frame);
        self.frame_signal_changed(k, e);
        if !self.rule("minecraft:entity_drops", true) || creative {
            return;
        }
        let d = self.hang_place(k, e).1;
        if with_frame {
            let id = if k == DKind::GlowFrame { "minecraft:glow_item_frame" } else { "minecraft:item_frame" };
            self.deco_drop_at(e, Some(d), named(id, e));
        }
        if let Some(it) = item {
            let chance = crate::nbtio::float(e, "ItemDropChance").unwrap_or(1.0);
            if self.life.rng.next_float() < chance {
                self.deco_drop_at(e, Some(d), it);
            }
        }
    }

    /// Item placed in an empty frame, otherwise rotation by an eighth.
    pub(super) fn frame_interact(&mut self, id: i32, k: DKind, slot: usize) -> bool {
        let Some(e) = self.deco_nbt(id).cloned() else { return false };
        if flag(&e, "Fixed") {
            return false;
        }
        let glow = k == DKind::GlowFrame;
        let at = nbtio::f64s::<3>(e.get("Pos")).unwrap_or_default();
        if e.get("Item").and_then(Stack::from_nbt).is_none() {
            let Some(held) = self.slots[slot].clone() else { return false };
            // The map's number is enough, whatever item carries it.
            let map = crate::items::component(&held, "minecraft:map_id").and_then(Nbt::as_i64);
            if map.is_some_and(|map| self.map_get(map as i32).is_some_and(|m| m.too_many_markers())) {
                return false;
            }
            let one = Stack { count: 1, ..held };
            let nbt = one.to_nbt(None);
            self.deco_edit(id, |n| nbtio::set(n, "Item", nbt));
            self.deco_data(id, vec![(9, Meta::Item(self.net(Some(&one))))]);
            self.add_item_sound(k, &e, at);
            self.frame_signal_changed(k, &e);
            self.game_event_at("minecraft:block_change", at, Some(Ent::Player));
            self.consume_held(slot);
            self.send_slot(slot);
            return true;
        }
        let s = if glow { "minecraft:entity.glow_item_frame.rotate_item" } else { "minecraft:entity.item_frame.rotate_item" };
        self.deco_sound(&e, s, 6, 1.0, 1.0);
        let r = ((int(&e, "ItemRotation").unwrap_or(0) + 1) % 8) as i8;
        self.deco_edit(id, |n| nbtio::set(n, "ItemRotation", Nbt::Byte(r)));
        self.deco_data(id, vec![(10, Meta::Int(i32::from(r)))]);
        self.frame_signal_changed(k, &e);
        self.game_event_at("minecraft:block_change", at, Some(Ent::Player));
        true
    }

    /// Reaction of frame `id` to the item a command gave it or took: neighbouring comparators
    /// notified. The sound of an item added comes from the frame read again.
    pub(crate) fn frame_item_reaction(&mut self, id: i32) {
        let Some(e) = self.deco_nbt(id).cloned() else { return };
        self.frame_signal_changed(kind_of(&e).unwrap_or(DKind::Frame), &e);
    }

    fn add_item_sound(&mut self, k: DKind, e: &Nbt, at: [f64; 3]) {
        let glow = k == DKind::GlowFrame;
        let s = if glow { "minecraft:entity.glow_item_frame.add_item" } else { "minecraft:entity.item_frame.add_item" };
        if !flag(e, "Silent") {
            self.world_sound(s, 6, at, 1.0, 1.0);
        }
    }

    /// Sound of the item a frame's compound `e` holds, made again every time the game reads one: it
    /// puts the item back into the frame. Nothing for an empty frame or another entity. For a frame
    /// already hung; see `new_frame_sound` for one built from its compound.
    pub(crate) fn frame_read_sound(&mut self, e: &Nbt) {
        if let Some(k) = garnished_frame(e) {
            self.add_item_sound(k, e, nbtio::f64s::<3>(e.get("Pos")).unwrap_or_default());
        }
    }

    /// The same for a hung frame whose compound `old` is replaced by `e`: the sound comes from the
    /// block `e` names, against the side the frame was hung on until then.
    pub(crate) fn frame_reread_sound(&mut self, e: &Nbt, old: Option<&Nbt>) {
        if let Some(k) = garnished_frame(e) {
            let facing = self.hang_place(k, old.unwrap_or(e)).1;
            self.add_item_sound(k, e, center(&frame_box(block_pos_of(e), facing, false)));
        }
    }

    /// The same for a frame built from its compound `e`: the item goes in before the frame is turned
    /// (it still faces south) and, summoned, before it is placed: the sound is made where `e` says,
    /// at the world's origin if it says nothing. Only when a player of this world hears it.
    pub(crate) fn new_frame_sound(&mut self, e: &Nbt) {
        self.new_frame_sound_facing(e, Dir::South, None);
    }

    /// The same for a frame a structure hangs with its item, turned from the start.
    pub(crate) fn structure_frame_sound(&mut self, e: &Nbt) {
        if let Some(k) = garnished_frame(e) {
            self.new_frame_sound_facing(e, self.hang_place(k, e).1, None);
        }
    }

    /// `chunk`: the one the frame is read with, silent for a guest who arrives with it.
    fn new_frame_sound_facing(&mut self, e: &Nbt, facing: Dir, chunk: Option<(i32, i32)>) {
        let Some(k) = garnished_frame(e) else { return };
        let at = center(&frame_box(block_pos_of(e), facing, false));
        let hears = |seat: Option<usize>, client_world: &str, pos: [f64; 3]| {
            self.stands_here(client_world)
                && (0..3).map(|i| (pos[i] - at[i]).powi(2)).sum::<f64>() < 16.0 * 16.0
                && !chunk.is_some_and(|c| self.arrives_with_chunk(seat, c))
        };
        if hears(self.installed_seat(), &self.client_world, self.pos)
            || self.kept_players().any(|(seat, c)| hears(seat, &c.client_world, c.pos))
        {
            self.add_item_sound(k, e, at);
        }
    }

    /// Sounds of the frames read with chunk `p`; silent while a world opens, the player joins once
    /// its surroundings are read.
    pub(super) fn loaded_frame_sounds(&mut self, p: (i32, i32)) {
        if self.prep.is_some() {
            return;
        }
        let list = self.entities.get(&p).into_iter().flatten();
        let frames: Vec<Nbt> = list.map(|(_, e)| e).filter(|e| garnished_frame(e).is_some()).cloned().collect();
        for e in &frames {
            self.new_frame_sound_facing(e, Dir::South, Some(p));
        }
    }

    /// Item or rotation of a frame changed: neighbouring comparators notified
    /// (the neighbour update for the output signal from the frame's block).
    pub(super) fn frame_signal_changed(&mut self, k: DKind, e: &Nbt) {
        let p = self.hang_place(k, e).0;
        let air = self.view().block(0);
        self.update_neighbour_for_output_signal(p, air);
    }

    /// Signal of a frame read by a comparator through a conductive block: the only frame
    /// facing `d` whose box touches block `p`; item present: rotation % 8 + 1,
    /// otherwise 0. `None`: no frame, or several.
    pub(crate) fn frame_signal_at(&self, p: P, d: Dir) -> Option<i32> {
        let cell = Aabb { min: p.map(f64::from), max: p.map(|v| f64::from(v) + 1.0) };
        let (cx, cz) = (p[0] >> 4, p[2] >> 4);
        let mut found = None;
        for l in &self.deco.live {
            if l.removed || !l.kind.frame() || (l.chunk.0 - cx).abs() > 1 || (l.chunk.1 - cz).abs() > 1 {
                continue;
            }
            let Some(e) = self.deco_nbt_near(l.id, Some(l.chunk)) else { continue };
            if self.hang_place(l.kind, e).1 != d || !self.deco_box(e).is_some_and(|b| b.intersects(&cell)) {
                continue;
            }
            if found.is_some() {
                return None;
            }
            let item = e.get("Item").is_some_and(Stack::readable);
            found = Some(if item { (int(e, "ItemRotation").unwrap_or(0) as i32) % 8 + 1 } else { 0 });
        }
        found
    }
}

#[cfg(test)]
#[path = "hanging_tests.rs"]
mod tests;
