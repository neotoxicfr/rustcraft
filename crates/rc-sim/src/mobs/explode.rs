//! Creeper explosion (§ 4.1): rays on the surface of a 16³ cube,
//! block resistance, damage and knockback of entities (visible part), blocks destroyed with their
//! loot (decay according to the rule), explosion packet to the player.

use rc_client::Event;
use rc_packets::entity::Particle;
use rc_packets::play::SoundRef;

use super::allies::Party;
use super::blast_rays::{self, BlastPaths, CellEffect, ExplosionRules};
use super::env::Fluid;
use super::mob::{Ent, Mob};
use super::mth::dist2;
use crate::block_loot::{BlockRemoval, Breaker};
use crate::commands::ents::E;
use crate::commands::scores::Team;
use crate::player::Stack;
use crate::progress::pred::Who;
use crate::server::Server;
use crate::tag_bits::TagId;
use crate::vitals::Thing;

/// Player behind a hit's damage (an explosion, a projectile, `damage … by` a player), read
/// before any other player is installed.
#[derive(Debug)]
pub(crate) struct PlayerAuthor {
    /// Entity id (recorded by each player it hurts as its last attacker).
    pub(crate) id: i32,
    /// Score name (teams, `pvp`).
    pub(crate) name: String,
    pub(crate) display: rc_text::Component,
    /// Its main-hand item when it bears a custom name (death message "… using …").
    pub(crate) named_item: Option<rc_text::Component>,
}

/// What an explosion with a player author did to one player: the hurt report (past the
/// invulnerability window). A death is credited by the victim itself (its recorded attacker).
type AuthorHit = Option<super::combat::HurtParts>;

#[cfg(test)]
thread_local! {
    /// Tests: primed TNT explosions of this thread, (dimension, passed through a portal).
    pub(crate) static TNT_BLASTS: std::cell::RefCell<Vec<(String, bool)>> = const { std::cell::RefCell::new(Vec::new()) };
    /// Tests: cells hit by each explosion of this thread.
    pub(crate) static BLAST_CELLS: std::cell::RefCell<Vec<BlastCells>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Tests: centre of an explosion and the cells it hit.
#[cfg(test)]
pub(crate) type BlastCells = ([f64; 3], Vec<[i32; 3]>);

/// What the destruction phase looks up once per explosion (`RUSTCRAFT_OPT_BLAST_LOOKUPS_ONCE`).
struct DestroyLookups {
    tnt: u16,
    air: u32,
}

/// Who stands behind the blocks an explosion destroys.
#[derive(Clone, Copy)]
struct BlastAuthors<'a> {
    /// The author of the damage (a creaking heart hit, the kill credit).
    damage: Option<Ent>,
    /// The owner a TNT blown up by this explosion is primed for.
    chained_tnt: Option<Ent>,
    /// The exploding entity itself, the `this` entity of the blocks' loot.
    source: Breaker<'a>,
}

/// Size of the stacks an explosion groups its loot in.
const BLAST_STACK: i32 = 16;

/// An explosion's loot, grouped in stacks of at most 16, each dropped where its first item came
/// from.
#[derive(Default)]
pub(crate) struct BlastLoot {
    pub stacks: Vec<([i32; 3], Stack)>,
    /// Indices of the stacks below 16, in order (`RUSTCRAFT_OPT_BLAST_OPEN_STACKS`): a full stack
    /// takes nothing more, so a new drop is only compared with these.
    open: Vec<usize>,
    open_only: bool,
}

impl BlastLoot {
    pub(crate) fn new(open_only: bool) -> BlastLoot {
        BlastLoot { open_only, ..BlastLoot::default() }
    }

    /// Loot `d` of the block at `p` merged into the stacks of the same item, in order; what is
    /// left starts a new stack at `p`.
    pub(crate) fn add(&mut self, p: [i32; 3], mut d: Stack) {
        if !self.open_only {
            for (_, st) in self.stacks.iter_mut() {
                if fill_stack(st, &mut d) {
                    break;
                }
            }
        } else {
            for &i in &self.open {
                if fill_stack(&mut self.stacks[i].1, &mut d) {
                    break;
                }
            }
            let stacks = &self.stacks;
            self.open.retain(|&i| stacks[i].1.count < BLAST_STACK);
        }
        if d.count > 0 {
            if d.count < BLAST_STACK {
                self.open.push(self.stacks.len());
            }
            self.stacks.push((p, d));
        }
    }
}

/// Moves what fits of `d` into `st` when they are the same item; true once `d` is used up.
fn fill_stack(st: &mut Stack, d: &mut Stack) -> bool {
    if !crate::items::same(st, d) {
        return false;
    }
    let room = (BLAST_STACK - st.count).max(0).min(d.count);
    st.count += room;
    d.count -= room;
    d.count <= 0
}

/// Interaction of an explosion with blocks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Blast {
    /// Mob: according to `mob_griefing`, decay according to `mob_explosion_drop_decay`.
    Mob,
    /// Block (crystal, bed…): always, decay according to `block_explosion_drop_decay`.
    Block,
    /// Primed TNT: always, decay according to `tnt_explosion_drop_decay`; true if it went
    /// through a portal.
    Tnt(bool),
    /// G5-F06: TNT minecart ("TNT" interaction); primed, it spares the rails and the block
    /// that carries them (zero resistance, never destroyed).
    TntCart { primed: bool },
    /// None; true with the calculator of an entity that went through a portal (its portal
    /// delay runs): the Nether portal neither resists nor counts as hit.
    None(bool),
    /// Bed or respawn anchor ("block"); anchor in water: its cell resists like water,
    /// even empty (own calculator for the explosion of a respawn anchor).
    Respawn(Option<[i32; 3]>),
}

impl Server {
    /// Resistance of the cell at `p` to an explosion, `None` for air without fluid, read the
    /// former way (one world read per test; the rays now read it once, `BlastWorld`).
    fn block_resistance(&self, p: [i32; 3]) -> Option<f32> {
        let state = self.st(p);
        if self.is_air(p) && self.mob_fluid(p) == Fluid::None {
            return None;
        }
        // Registry resistance (extracted from the game, per state), and 100 for water and lava.
        let fluid = match self.mob_fluid(p) {
            Fluid::None => 0.0,
            _ => 100.0,
        };
        let block = self.data.blast.get(state as usize).copied().unwrap_or(0.0);
        Some(block.max(fluid))
    }

    /// Explosion of a mob ("mob" interaction); `source` is excluded from the damage.
    pub(crate) fn mob_explode(&mut self, source: &Mob, center: [f64; 3], radius: f32) {
        // Direct source = cause = the creeper: player_explosion (message "blown up by").
        self.explode_core(
            Some(source),
            Some(Ent::Mob(source.id)),
            Some(source.id),
            center,
            radius,
            false,
            "minecraft:player_explosion",
        );
    }

    /// Explosion ("mob" interaction): author (mob held out of the list, or entity),
    /// mob excluded, fire placed (F12: ghast fireball), damage type.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn explode_core(
        &mut self,
        source: Option<&Mob>,
        by: Option<Ent>,
        exclude: Option<i32>,
        center: [f64; 3],
        radius: f32,
        fire: bool,
        ty: &str,
    ) {
        self.explode_with(source, by, exclude, center, radius, fire, ty, Blast::Mob);
    }

    /// Explosion of a primed TNT (`tnt`: its identifier, outside the blast), author of the priming if any
    /// (then of the "player" type, like any explosion with an author and a direct entity).
    /// `used_portal`: TNT that went through a portal (the game's own calculator: the Nether portal
    /// does not resist and does not break). `wet`: TNT in water (direct source of the decorations).
    pub(crate) fn tnt_explode(
        &mut self,
        tnt: i32,
        center: [f64; 3],
        radius: f32,
        by: Option<Ent>,
        wet: bool,
        used_portal: bool,
    ) {
        self.deco.blast_wet = wet;
        #[cfg(test)]
        TNT_BLASTS.with_borrow_mut(|v| v.push((self.dim.name.clone(), used_portal)));
        let ty = if by.is_some() { "minecraft:player_explosion" } else { "minecraft:explosion" };
        self.explode_with(None, by, Some(tnt), center, radius, false, ty, Blast::Tnt(used_portal));
    }

    /// Explosion according to its interaction with blocks (F15: crystal "block", dragon respawn
    /// "none").
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn explode_with(
        &mut self,
        source: Option<&Mob>,
        by: Option<Ent>,
        exclude: Option<i32>,
        center: [f64; 3],
        radius: f32,
        fire: bool,
        ty: &str,
        blast: Blast,
    ) {
        let paths = BlastPaths::current();
        // G5-F06: projectile direct source (taken before any chain explosion).
        let direct = self.carts.blast_direct.take();
        // L10-COMBAT: the projectile being resolved is the direct entity of its own explosion
        // only (fireball, skull); another exploding entity (crystal set off by an arrow, TNT,
        // minecart) is the direct entity of the damage it deals and hides it. Restored after.
        let outer_hit = if direct.is_none() { self.proj.direct_hit.take() } else { None };
        let me = self.proj.blast_next.take();
        let outer_ent = std::mem::replace(&mut self.proj.blast_ent, me);
        // What the clients are told touched: the exploding entity (never one of its victims), or the
        // projectile being resolved.
        let outer_hitting = self.proj.hitting;
        let blast_id = self.proj.blast_id_next.take();
        self.proj.hitting = source.map(|m| m.id).or(blast_id).or(exclude).or(outer_hitting);
        let by_next = self.proj.blast_by_next.take();
        let exploding = source.map(|m| m.uuid).or(by_next);
        let outer_by = std::mem::replace(&mut self.proj.blast_by, exploding);
        let name = self.proj.blast_name_next.take();
        let silent = std::mem::take(&mut self.proj.blast_silent_next) || source.is_some_and(|m| m.x.silent);
        let outer_name = std::mem::replace(&mut self.proj.blast_name, name);
        // Direct source in water: the exploding mob, otherwise the value
        // set by the caller (TNT, projectile), consumed here.
        let direct_wet = source.map_or(self.deco.blast_wet, |m| m.in_water);
        self.deco.blast_wet = false;
        // `explode` event at the centre; creature source here, the other sources (projectile,
        // crystal, none) emit it before the call.
        if let Some(m) = source {
            let src = Some(super::recent::vibration::Src::Living(Ent::Mob(m.id)));
            self.game_event_src("minecraft:explode", center, src, None);
        }
        let mob_griefing = self.rule("minecraft:mob_griefing", true);
        let (griefing, decay) = match blast {
            Blast::Mob => (mob_griefing, self.rule("minecraft:mob_explosion_drop_decay", true)),
            Blast::Block | Blast::Respawn(_) => (true, self.rule("minecraft:block_explosion_drop_decay", true)),
            Blast::Tnt(_) | Blast::TntCart { .. } => (true, self.rule("minecraft:tnt_explosion_drop_decay", false)),
            Blast::None(_) => (false, false),
        };
        // Dropped items, orbs, falling blocks: touched if the mob rule allows it
        // or if the explosion destroys blocks (a bed or an anchor included).
        let blocklike = mob_griefing || griefing;
        // 1. Blocks hit. They keep the order the rays first reached them, which the shuffle of
        // the destruction starts from; the game's own hash set has another order, so a given
        // random shuffles them differently (the distribution is the same).
        let mut blast_cells = self.explosion_cells(center, radius, blast, paths);
        let count = blast_cells.len() as i32;
        #[cfg(test)]
        BLAST_CELLS.with_borrow_mut(|v| v.push((center, blast_cells.clone())));
        // 2. Entities. The author held out of the list (creeper, wither being ticked) stays
        // findable by identifier for the time of the damage (warden anger, gossip…).
        if let Some(s) = source {
            self.ghost_push(s);
        }
        let double = radius * 2.0;
        let mut player_kb = None;
        let mut peers: Vec<(Option<usize>, Option<[f64; 3]>)> = Vec::new();
        // The game reaches no entity at all when the radius is under 1e-5 (zero, negative): the
        // divisions by the radius below would send a player 10 blocks away flying, or give NaN.
        // A NaN radius is not under it, and goes on like the game (hence the negated comparison).
        #[allow(clippy::neg_cmp_op_on_partial_ord)]
        let reaches_entities = !(radius < 1.0e-5);
        if reaches_entities {
            let thing = self.proj.blast_name.clone().map(Thing::Nobodys);
            self.with_thing_named(thing, |s| s.explosion_hits_mobs(center, double, exclude, by, ty, paths));
            // The current player, then the other players of the local network: hurt and pushed like
            // the host (W8c: the direct cause is the explosion's, whoever is installed).
            let cause = match (source, blast) {
                (Some(s), _) => Some(s.kind.info().name),
                (None, Blast::Tnt(_)) => Some("minecraft:tnt"),
                _ => self.prog.expl_cause_next,
            };
            // A player author (TNT primer, crystal breaker…) read now: once another player is
            // installed, `Ent::Player` designates that one.
            let author =
                if by == Some(Ent::Player) { self.player_author(E::Player) } else { None };
            let (kb, own) = self.explosion_player(source, by, ty, center, double, cause, author.as_ref());
            player_kb = kb;
            // The author hurt by its own explosion: `player_hurt_entity` on itself; no kill credit
            // (the game never credits a player with its own death).
            if let Some((original, taken, blocked)) = own {
                let me = Who::E(E::Player);
                self.s9_player_hurt_living(me, ty, original, taken, blocked);
            }
            for o in self.lan_peers().into_iter().filter(|o| o.game_mode != 3) {
                let (kb, hit) = self
                    .as_player(o.who, |sv| sv.explosion_player(source, by, ty, center, double, cause, author.as_ref()));
                // Credited to the author (the current player again); its death credits the author
                // through the attacker it recorded.
                if let Some((original, taken, blocked)) = hit {
                    self.s9_player_hurt_living(Who::E(E::OtherPlayer(o.id)), ty, original, taken, blocked);
                }
                peers.push((o.who, kb));
            }
            // Non-living entities of blocks and loot: primed TNT, falling block, item, orb.
            self.explosion_hits_objects(center, radius, exclude, ty, by, direct_wet, blocklike);
            // G5-F06: minecarts (direct source: exploding projectile, otherwise none).
            self.with_direct(direct, |s| s.carts_explosion_hit(center, radius, exclude, ty, by));
            // Projectiles hurt and pushed (fireballs and wind charges: the author becomes their
            // owner); displays, markers, interactions and clouds pushed.
            let owner = self.blast_owner_uuid(by, source);
            self.explosion_projectiles(center, radius, owner, 1.0, true);
            self.blast_push_still(center, radius, 1.0);
            // F15: crystals (destroyed without a new explosion) and shulker bullets in the radius.
            self.end_explosion_hits(center, radius, by, ty, exclude);
        }
        if source.is_some() {
            self.ghost_pop();
        }
        self.proj.blast_ent = outer_ent;
        self.proj.blast_by = outer_by;
        self.proj.blast_name = outer_name;
        if direct.is_none() {
            self.proj.direct_hit = outer_hit;
        }
        self.proj.hitting = outer_hitting;
        // 3. Blocks destroyed (shuffled, loot grouped by 16).
        if griefing {
            // Beehives: emergency exit if the direct source is a TNT, a creeper, a wither skull,
            // the wither or a TNT minecart; bees angered after the breaking.
            // (A TNT interaction from a mob, the sulfur cube, does not count.)
            let hive_release = (source.is_none() && matches!(blast, Blast::Tnt(_) | Blast::TntCart { .. }))
                || source.is_some_and(|m| matches!(m.kind, super::species::Kind::Creeper | super::species::Kind::Wither))
                || self.prog.expl_cause_next == Some("minecraft:wither_skull");
            #[cfg(test)]
            crate::compare_probe::order_as_the_game(&mut blast_cells);
            self.mobs.rng.shuffle(&mut blast_cells);
            let decay_radius = decay.then_some(radius);
            // A TNT blown up here is primed for the living entity behind the blast: the author
            // when the direct source is a creature, a primed TNT or a projectile; nobody behind a
            // crystal, a TNT minecart or a respawn point, which name no author themselves.
            let tnt_owner = if matches!(blast, Blast::Mob | Blast::Tnt(_)) { by } else { None };
            // A creature is held; of the others only the type is known here. Nothing explodes for a
            // respawn point nor for the dragon's pillars.
            let source = match (source, blast) {
                (Some(m), _) => Breaker::Entity(m.into()),
                (None, Blast::Tnt(_)) => Breaker::Typed("minecraft:tnt"),
                (None, Blast::TntCart { .. }) => Breaker::Typed("minecraft:tnt_minecart"),
                (None, Blast::Respawn(_)) => Breaker::Nobody,
                (None, _) => self.prog.expl_cause_next.map_or(Breaker::Nobody, Breaker::Typed),
            };
            let authors = BlastAuthors { damage: by, chained_tnt: tnt_owner, source };
            self.destroy_blown_blocks(&blast_cells, ty, authors, hive_release, decay_radius, paths);
        }
        // F12: fire: one cell in three, empty, above a full block.
        if fire {
            for p in blast_cells.iter().copied() {
                if self.mobs.rng.next_int_bound(3) == 0 && self.is_air(p) && self.solid_render([p[0], p[1] - 1, p[2]]) {
                    let f = self.fire_state_for(p);
                    self.set_block(p, f, crate::blocks::flag::ALL);
                }
            }
        }
        // 4. Its knockback to each player it pushed (also given to its server velocity), then the
        //    packet to those within 64 blocks.
        let small = radius < 2.0 || !griefing;
        let indexed = paths.lookups_once;
        let ex = rc_client::extra::Explosion {
            center,
            radius,
            blocks: count,
            particle: Some(
                self.blast_particle(if small { "minecraft:explosion" } else { "minecraft:explosion_emitter" }, indexed),
            ),
            sound: (!silent).then(|| SoundRef::Id(self.sound_event_id("minecraft:entity.generic.explode", indexed))),
            block_particles: vec![
                (self.blast_particle("minecraft:poof", indexed), 0.5, 1.0, 1),
                (self.blast_particle("minecraft:smoke", indexed), 1.0, 1.0, 1),
            ],
        };
        self.send_explosion(ex, player_kb, &peers);
    }

    /// The cells hit by the rays of an explosion (phase 1), in the order first reached.
    fn explosion_cells(&mut self, center: [f64; 3], radius: f32, blast: Blast, paths: BlastPaths) -> Vec<[i32; 3]> {
        let rules = ExplosionRules {
            water_cell: match blast {
                Blast::Respawn(w) => w,
                _ => None,
            },
            portal_immune: matches!(blast, Blast::Tnt(true) | Blast::None(true)),
            nether_portal: self.table().block_id("nether_portal"),
            rail_safe: matches!(blast, Blast::TntCart { primed: true }),
            dangerous_wither: self.mobs.wither.dangerous_blast,
        };
        if paths.one_state_read {
            return self.walk_blast_rays(center, radius, paths, |world, p| world.explosion_effect(p, &rules));
        }
        let draws = self.ray_draws();
        let heights = self.world_heights();
        blast_rays::hit_cells(center, radius, &draws, heights, paths, |p| self.explosion_effect_by_reads(p, &rules))
    }

    /// What cell `p` does to the rays, read the former way, a read of the world per test
    /// (`RUSTCRAFT_OPT_BLAST_ONE_STATE_READ=0`).
    fn explosion_effect_by_reads(&self, p: [i32; 3], rules: &ExplosionRules) -> CellEffect {
        let water = match rules.water_cell {
            Some(w) if w == p => Some(100.0),
            _ => None,
        };
        // TNT that went through a portal: the Nether portal without resistance or destruction.
        let immune = rules.portal_immune && self.view().block(self.st(p)) == rules.nether_portal;
        // Primed TNT minecart: rails and their support spared.
        let spared = rules.rail_safe
            && (self.btag_id(p, TagId::Rails) || self.btag_id([p[0], p[1] + 1, p[2]], TagId::Rails));
        if immune {
            return CellEffect::IGNORED;
        }
        match water.or_else(|| self.block_resistance(p)) {
            // Blue wither skull: destructible blocks resist less.
            Some(r) => CellEffect::resisting(if spared { 0.0 } else { self.wither_blast_resistance(p, r) }, !spared),
            None => CellEffect { drop: 0.0, hittable: !spared },
        }
    }

    /// Mobs hurt and pushed by an explosion; `double`: twice its radius. A digging or emerging
    /// warden ignores explosions (neither hurt nor pushed); one the exploding entity's team spares
    /// is only pushed.
    #[allow(clippy::too_many_arguments)]
    fn explosion_hits_mobs(
        &mut self,
        center: [f64; 3],
        double: f32,
        exclude: Option<i32>,
        by: Option<Ent>,
        ty: &str,
        paths: BlastPaths,
    ) {
        let ids = self.mobs_in_blast_reach(center, f64::from(double), paths, |o| {
            Some(o.id) != exclude && !super::recent::ignores_explosion(o)
        });
        for id in ids {
            let Some(i) = self.mob_index(id) else { continue };
            let Some(mut o) = self.mobs.list.take(i) else { continue };
            self.blast_hits_mob(&mut o, center, double, by, ty, None);
            self.mobs.list.put(i, o);
        }
    }

    /// The part of an explosion mob `o` takes, held out of the list; `double`: twice the radius;
    /// `seen`: its part the centre sees, when the blocks have changed since.
    pub(crate) fn blast_hits_mob(
        &mut self,
        o: &mut Mob,
        center: [f64; 3],
        double: f32,
        by: Option<Ent>,
        ty: &str,
        seen: Option<f32>,
    ) {
        let pos = o.pos();
        let dist = dist2(pos, center).sqrt() / f64::from(double);
        if dist > 1.0 {
            return;
        }
        let dir = super::mth::normalize([pos[0] - center[0], o.eye_y() - center[1], pos[2] - center[2]]);
        let exposure = seen.unwrap_or_else(|| self.seen_percent(center, &o.bbox()));
        let pow = (1.0 - dist) * f64::from(exposure);
        let dmg = ((pow * pow + pow) / 2.0 * 7.0 * f64::from(double) + 1.0) as f32;
        if rc_data::env_flag!("RUSTCRAFT_S4LOG") {
            eprintln!("explosion: mob {} at {pos:?}, distance {dist:.3}, seen part {exposure}, damage {dmg}", o.id);
        }
        // Ghast hit by the explosion of a fireball sent back by the player: 1,000.
        let reflected = super::nether::reflected_fireball(o, self.mobs.fireballs.direct_large, by);
        let dmg = if reflected { 1000.0 } else { dmg };
        if self.blast_may_hurt(Party::Mob(o)) {
            self.mob_hurt(o, ty, dmg, by, Some(center));
        }
        // Knockback power, then along the direction; reduced by the explosion
        // knockback resistance (Blast Protection), like the game.
        let knockback = (1.0 - dist) * f64::from(exposure) * (1.0 - o.attrs.explosion_kb_resistance.value());
        self.blast_pushes_mob(o, dir.map(|v| v * knockback));
    }

    /// An explosion's push on mob `o`: none for a passenger; the player who pilots it is told, and
    /// moves it.
    pub(crate) fn blast_pushes_mob(&self, o: &mut Mob, push: [f64; 3]) {
        if o.mount.vehicle.is_some() {
            return;
        }
        if Self::player_controls(o) {
            self.tell_pilot_push(o.id, o.mount.passengers.first(), push);
            return;
        }
        o.vel = std::array::from_fn(|i| o.vel[i] + push[i]);
        o.needs_sync = true;
    }

    /// An explosion's push on minecart or boat `c`, as on a mob.
    pub(crate) fn blast_pushes_cart(&self, c: &mut crate::minecart::Cart, push: [f64; 3]) {
        if self.rides.vehicle_of(c.id).is_some() {
            return;
        }
        if crate::boat::riding::player_pilots(c) {
            self.tell_pilot_push(c.id, c.passengers.first(), push);
            return;
        }
        c.vel = std::array::from_fn(|i| c.vel[i] + push[i]);
        c.needs_sync = true;
    }

    /// Tells the player `pilot` what an explosion adds to the velocity of its vehicle `id`.
    fn tell_pilot_push(&self, id: i32, pilot: Option<&super::mob::Passenger>, push: [f64; 3]) {
        if let Some(super::mob::Passenger::Player(player)) = pilot {
            let impulse = super::track::lp_quantize(push);
            self.send_to_player_entity(*player, Event::Entity(rc_client::EntityEvent::Push { id, impulse }));
        }
    }

    /// Team without friendly fire of the exploding entity, whose members it does not hurt.
    fn blast_team(&self) -> Option<&Team> {
        let team = self.cmd.scores.team_of_uuid(self.proj.blast_by?);
        team.filter(|t| !t.friendly_fire)
    }

    /// The exploding entity may hurt `to` (which it pushes anyway).
    fn blast_may_hurt(&self, to: Party) -> bool {
        self.team_allows_damage(self.blast_team(), to)
    }

    /// [`Self::blast_may_hurt`] for the entity of `uuid`, neither a player nor a mob.
    pub(crate) fn blast_may_hurt_object(&self, uuid: u128) -> bool {
        self.blast_team().is_none_or(|t| !self.cmd.scores.uuid_in_team(uuid, &t.name))
    }

    /// Identifiers of the mobs an explosion may reach, in list order, `keep` deciding for each:
    /// with `RUSTCRAFT_OPT_BLAST_MOBS_IN_BOX`, only those whose box meets the game's box around
    /// the explosion (twice the radius plus one block each way, whole blocks), which holds every
    /// mob within reach; their distance is tested again when hit.
    pub(crate) fn mobs_in_blast_reach(
        &self,
        center: [f64; 3],
        double: f64,
        paths: BlastPaths,
        keep: impl Fn(&Mob) -> bool,
    ) -> Vec<i32> {
        let reach = rc_physics::Aabb {
            min: center.map(|c| (c - double - 1.0).floor()),
            max: center.map(|c| (c + double + 1.0).floor()),
        };
        self.mobs
            .list
            .iter()
            .filter(|o| !paths.mobs_in_box || reach.intersects(&o.bbox()))
            .filter(|o| keep(o))
            .map(|o| o.id)
            .collect()
    }

    /// Blocks destroyed by an explosion, `cells` already shuffled: TNT primed in place, the
    /// others dropping their loot (grouped in stacks of 16, `decay_radius` for the explosion
    /// decay) and beehives emptied (`hive_release`: the bees' emergency exit).
    fn destroy_blown_blocks(
        &mut self,
        cells: &[[i32; 3]],
        ty: &str,
        authors: BlastAuthors<'_>,
        hive_release: bool,
        decay_radius: Option<f32>,
        paths: BlastPaths,
    ) {
        // Looked up once per explosion instead of once per block (by name).
        let lookups = paths.lookups_once.then(|| DestroyLookups {
            tnt: self.table().block_id("tnt"),
            air: self.default_state("minecraft:air"),
        });
        let mut loot = BlastLoot::new(paths.open_stacks);
        // Block names read through a shared handle: no name copied per blown block.
        let data = std::sync::Arc::clone(&self.data);
        for p in cells.iter().copied() {
            if self.is_air(p) {
                continue;
            }
            let s = self.st(p);
            let is_tnt = match &lookups {
                Some(l) => l.tnt != u16::MAX && self.view().block(s) == l.tnt,
                None => self.state_name(s) == "minecraft:tnt",
            };
            self.heart_explosion_hit(p, s, ty, authors.damage);
            let air = lookups.as_ref().map_or_else(|| self.default_state("minecraft:air"), |l| l.air);
            // TNT: no loot, a primed TNT with a short fuse takes its place.
            if is_tnt {
                self.set_block(p, air, crate::blocks::flag::ALL);
                self.tnt_was_exploded(p, authors.chained_tnt);
                continue;
            }
            let hive = self.view().kind(s) == crate::blocks::Kind::Beehive;
            if hive {
                self.hive_blown(p, hive_release);
            }
            // The after-break effects come before the loot, like the game (same random sequence).
            self.blown_block_after_break(&data, p, s, authors.damage == Some(Ent::Player));
            // Drawn whatever the `block_drops` rule says: `pop_resource` reads it.
            let how = BlockRemoval::Blown { radius: decay_radius, source: authors.source };
            for d in self.draw_block_loot(p, s, how) {
                loot.add(p, d);
            }
            // Contents thrown by the removal itself (`container_broken` in `set_block`).
            self.set_block(p, air, crate::blocks::flag::ALL);
            if hive {
                crate::mobs::wild::hive::anger_nearby(self, p);
            }
        }
        for (p, s) in loot.stacks {
            self.pop_resource(p, s);
        }
    }

    /// After-break effects of a block an explosion destroys, with an empty tool: the silverfish
    /// of an infested block (when blocks drop), the experience of an ore, sculk or spawner only
    /// when a player set the explosion off.
    fn blown_block_after_break(&mut self, data: &rc_data::VersionData, p: [i32; 3], state: u32, by_player: bool) {
        let Some(block) = data.block_of(state).map(|b| b.name.as_str()) else { return };
        if by_player {
            self.drop_block_xp(p, block, None);
        }
        self.infested_broken(p, block, None);
    }

    /// Particle of an explosion packet named `name`; `indexed`: found through the registry's
    /// name index (otherwise by a walk over its entries).
    pub(crate) fn blast_particle(&self, name: &str, indexed: bool) -> Particle {
        Particle {
            kind: self.registry_entry_id("minecraft:particle_type", name, indexed),
            color: 0,
            state: 0,
            item: None,
            scale: 1.0,
            color2: 0,
            vib: None,
            trail: None,
        }
    }

    /// Network id of sound event `name` (0 when unknown), like [`Server::blast_particle`].
    pub(crate) fn sound_event_id(&self, name: &str, indexed: bool) -> i32 {
        self.registry_entry_id("minecraft:sound_event", name, indexed)
    }

    fn registry_entry_id(&self, registry: &str, name: &str, indexed: bool) -> i32 {
        let registry = self.data.registry(registry);
        let id = if indexed {
            registry.and_then(|r| r.id(name))
        } else {
            registry.and_then(|r| r.entries.iter().position(|e| e == name)).map(|i| i as u32)
        };
        id.unwrap_or(0) as i32
    }

    /// The explosion reaching the installed player (spectators excluded, and a player standing in
    /// another world than the explosion's, `execute in`): impact point and cause
    /// (`fall_after_explosion`), impulse grace cancelled, damage (from its author when a mob is
    /// behind it), then its knockback added to its server velocity and returned for its packet, unless
    /// explosions do not push it. `double`: twice the radius. A player `author` is refused
    /// by the `pvp` rule or a common team without friendly fire (the push stays; the same when it
    /// is the exploding entity that shares such a team with the player), otherwise named
    /// as the attacker (death message, `killed_by`); then also returned: the hurt report if the
    /// hit went past the invulnerability window, and the player's name if it died of it.
    #[allow(clippy::too_many_arguments)]
    fn explosion_player(
        &mut self,
        source: Option<&Mob>,
        by: Option<Ent>,
        ty: &str,
        center: [f64; 3],
        double: f32,
        cause: Option<&'static str>,
        author: Option<&PlayerAuthor>,
    ) -> (Option<[f64; 3]>, AuthorHit) {
        let none = (None, None);
        if self.game_mode == 3 || !self.player_stands_here() {
            return none;
        }
        let t = Ent::Player;
        let (Some(pos), Some(eye), Some(bb)) = (self.ent_pos(t), self.ent_eye(t), self.ent_bbox(t)) else { return none };
        let dist = dist2(pos, center).sqrt() / f64::from(double);
        if dist > 1.0 {
            return none;
        }
        let dir = super::mth::normalize([pos[0] - center[0], eye - center[1], pos[2] - center[2]]);
        let exposure = self.seen_percent(center, &bb);
        let pow = (1.0 - dist) * f64::from(exposure);
        let dmg = ((pow * pow + pow) / 2.0 * 7.0 * f64::from(double) + 1.0) as f32;
        if rc_data::env_flag!("RUSTCRAFT_S4LOG") {
            eprintln!("explosion: {t:?} at {pos:?}, distance {dist:.3}, seen part {exposure}, damage {dmg}");
        }
        // F12: author out of the list (creeper) or found again (ghast), otherwise anonymous.
        let owner = match (source, by) {
            (Some(s), _) => Some(s.clone()),
            (None, Some(Ent::Mob(id))) => self.mob_ref(id).cloned(),
            _ => None,
        };
        // W8c: source = the exploding entity (creeper: alive) or the centre.
        self.prog.dmg_src = crate::item_use::DmgSrc {
            pos: Some(center),
            direct_living: source.is_some(),
            attacker_pos: source.map(|s| s.pos()),
            ..Default::default()
        };
        let mut hit = None;
        match (owner, author) {
            _ if !self.blast_may_hurt(Party::Player) => {
                self.prog.dmg_src = Default::default(); // refused before the hurt that takes it
            }
            (Some(o), _) => {
                self.player_hurt_by_mob(&o, ty, dmg, Some((center[0] - pos[0], center[2] - pos[2])));
            }
            (None, Some(a)) => {
                if !self.refuses_player_damage(&a.name) {
                    self.prog.attacker_player = Some((a.display.clone(), a.named_item.clone()));
                    self.hurt_by_player(ty, dmg, a.id);
                    self.prog.attacker_player = None;
                    hit = self.prog.hurt_parts.take();
                } else {
                    self.prog.dmg_src = Default::default(); // refused before the hurt that takes it
                }
            }
            (None, None) => {
                let thing = self.proj.blast_name.clone().map(Thing::Nobodys);
                self.with_thing_named(thing, |s| s.hurt(ty, dmg));
            }
        }
        // Noted after the hit, which got a sleeper up beside its bed.
        let at = self.pos;
        self.prog.expl_impact = Some((at, cause.map(str::to_owned)));
        // Ordinary explosion: the grace of an impulse in progress is cancelled.
        self.life.vit.impulse_from_explosion(false, at);
        // W8a: explosion knockback resistance (Blast Protection). Power computed from one block
        // then applied directionally, like the game.
        let r = self.player_attribute("minecraft:explosion_knockback_resistance");
        let power = (1.0 - dist) * f64::from(exposure) * (1.0 - r);
        if !self.pushed_by_explosions() {
            return (None, hit);
        }
        let kb = dir.map(|v| v * power);
        self.player_push(kb);
        (Some(kb), hit)
    }

    /// Explosions push the installed player: not one flying in creative mode, nor a passenger.
    pub(crate) fn pushed_by_explosions(&self) -> bool {
        self.game_mode != 3 && !(self.game_mode == 1 && self.flying) && !self.player_riding_any()
    }

    /// Player `e` (the installed one or another) as the author of a hit; `None` for any other
    /// entity.
    pub(crate) fn player_author(&self, e: E) -> Option<PlayerAuthor> {
        let (id, name, slots, held) = match e {
            E::Player => (self.player_id, &self.name, &self.slots, self.held),
            E::OtherPlayer(id) => {
                let c = self.other_player(id)?;
                (id, &c.name, &c.slots, c.held)
            }
            _ => return None,
        };
        let main_hand = slots.get(36 + held as usize).and_then(Option::as_ref);
        let named_item = main_hand
            .filter(|s| crate::items::component(s, "minecraft:custom_name").is_some())
            .map(|s| self.stack_display(s));
        Some(PlayerAuthor { id, name: name.clone(), display: self.ent_display(e), named_item })
    }

    /// Knockback of each player an explosion pushed (`own`: the current player's; `peers`: those of other
    /// players by seat), then the explosion packet to each player of its world within 64 blocks of its
    /// centre.
    pub(crate) fn send_explosion(
        &mut self,
        ex: rc_client::extra::Explosion,
        own: Option<[f64; 3]>,
        peers: &[(Option<usize>, Option<[f64; 3]>)],
    ) {
        if self.muted {
            return;
        }
        let center = ex.center;
        if self.lan.is_none() {
            self.tell_push(own);
            if dist2(self.pos, center) < 4096.0 {
                let _ = self.send(Event::Explode(Box::new(ex)));
            }
            return;
        }
        self.tell_push(own);
        for &(who, push) in peers {
            self.as_player(who, |sv| sv.tell_push(push));
        }
        // Only the players standing in the explosion's world get the packet (the game sends it to
        // the players of the level). The current player may stand elsewhere (`execute in`).
        if self.player_stands_here() && dist2(self.pos, center) < 4096.0 {
            let _ = self.send_to_current(Event::Explode(Box::new(ex.clone())));
        }
        // The others are chosen before `as_player`, which would carry the range test into the
        // guest's own world, where the same coordinates may well be in range.
        let mut seats: Vec<Option<usize>> =
            self.kept_players().filter(|(_, c)| self.stands_here(&c.client_world)).map(|(seat, _)| seat).collect();
        // Stable: the host first, the guests in their arrival order (`other_player_seats`).
        seats.sort_by_key(Option::is_some);
        for who in seats {
            let theirs = ex.clone();
            self.as_player(who, |sv| {
                if dist2(sv.pos, center) < 4096.0 {
                    let _ = sv.send_to_current(Event::Explode(Box::new(theirs)));
                }
            });
        }
    }


    /// Tells the current player what an explosion adds to its velocity.
    fn tell_push(&mut self, push: Option<[f64; 3]>) {
        if let Some(v) = push {
            let impulse = super::track::lp_quantize(v);
            let _ = self.send_to_current(Event::Entity(rc_client::EntityEvent::Push { id: self.player_id, impulse }));
        }
    }

    /// Default state of block `name` (0, air, when unknown), through the block name index
    /// (`RUSTCRAFT_OPT_NAMEINDEX=0`: a walk over the block list).
    pub(crate) fn default_state(&self, name: &str) -> u32 {
        self.data.default_state_of(name).unwrap_or(0)
    }
}

#[cfg(test)]
mod blast_edge_tests {
    use super::Blast;
    use crate::player::Stack;
    use crate::tests_g3f13::open;

    fn command(p: &mut crate::blocks::probe::Probe, c: &str) {
        let src = p.s.server_source();
        let (ok, _) = p.s.perform(src, c);
        assert!(ok, "command refused: {c}");
    }

    /// Fresh flat world, the player standing at the world's origin, mobs not spawning.
    fn probe(tag: &str) -> crate::blocks::probe::Probe {
        let (mut p, _dir) = open(tag);
        p.s.life.vit.health = 20.0;
        p.s.mobs.player_vel = [0.0; 3];
        p
    }

    /// A bed or an anchor blowing up is a "block" explosion: it destroys blocks whatever the
    /// mob rule says, so it also takes the items lying on the ground (the game's blocklike
    /// entities). Before, only a creeper-like mob rule or crystals, TNT and carts did, and with
    /// `mob_griefing` off an item next to a bed or an anchor blast was left alone.
    #[test]
    fn respawn_blast_takes_ground_items_without_mob_griefing() {
        let mut p = probe("blast-respawn-items");
        command(&mut p, "gamerule minecraft:mob_griefing false");
        let center = [64.5, -59.5, 0.5];
        let stick = Stack { id: "minecraft:stick".into(), count: 1, components: None };
        p.s.spawn_item([66.5, -60.0, 0.5], [0.0; 3], stick, 0);
        let id = p.s.life.drops.last().expect("item laid").id;
        p.s.explode_with(None, None, None, center, 5.0, false, "minecraft:bad_respawn_point", Blast::Respawn(None));
        let touched = p.s.life.drops.iter().find(|d| d.id == id).is_none_or(|d| {
            d.is_removed() || d.health < 5 || d.vel != [0.0; 3]
        });
        assert!(touched, "the item next to the bed or anchor blast was not touched");
    }

    /// An explosion whose radius is under 1e-5 reaches no entity: a negative radius (a fireball
    /// charged with a negative power) used to give a player ten blocks away a normalized distance
    /// of -5, and a zero radius with the player on the centre a NaN push.
    #[test]
    fn explosion_without_radius_reaches_nobody() {
        let mut p = probe("blast-no-radius");
        let at = [p.s.pos[0], p.s.pos[1], p.s.pos[2]];
        p.s.explode_with(
            None,
            None,
            None,
            [at[0] + 10.0, at[1] + 1.0, at[2]],
            -1.0,
            false,
            "minecraft:explosion",
            Blast::None(false),
        );
        assert_eq!(p.s.mobs.player_vel, [0.0; 3], "pushed by an explosion of negative radius");
        assert_eq!(p.s.life.vit.health, 20.0, "hurt by an explosion of negative radius");
        let on_player = [at[0], at[1] + 1.0, at[2]];
        p.s.explode_with(None, None, None, on_player, 0.0, false, "minecraft:explosion", Blast::None(false));
        assert_eq!(p.s.mobs.player_vel, [0.0; 3], "pushed by an explosion of zero radius");
        assert_eq!(p.s.life.vit.health, 20.0, "hurt by an explosion of zero radius");
    }
}
