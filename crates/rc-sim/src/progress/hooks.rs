//! Game events seen by the statistics and advancements (S9): a one-line call from
//! the game code (S2, S4, S6, S7) to these functions, which count like the official game and
//! trigger the corresponding criteria.

use rc_proto::nbt::Nbt;

use super::pred::{Dmg, Who};
use crate::commands::ents::E;
use crate::mobs::mob::{Ent, Mob};
use crate::player::Stack;
use crate::server::Server;

/// "Interaction" statistic of an opened block (blocks with a menu).
fn interact_stat(block: &str) -> Option<&'static str> {
    let b = block.trim_start_matches("minecraft:");
    Some(match b {
        "chest" => "open_chest",
        "trapped_chest" => "trigger_trapped_chest",
        "ender_chest" => "open_enderchest",
        "barrel" => "open_barrel",
        "furnace" => "interact_with_furnace",
        "blast_furnace" => "interact_with_blast_furnace",
        "smoker" => "interact_with_smoker",
        "crafting_table" => "interact_with_crafting_table",
        "brewing_stand" => "interact_with_brewingstand",
        "beacon" => "interact_with_beacon",
        "dispenser" => "inspect_dispenser",
        "dropper" => "inspect_dropper",
        "hopper" => "inspect_hopper",
        "anvil" | "chipped_anvil" | "damaged_anvil" => "interact_with_anvil",
        "grindstone" => "interact_with_grindstone",
        "smithing_table" => "interact_with_smithing_table",
        "stonecutter" => "interact_with_stonecutter",
        "loom" => "interact_with_loom",
        "cartography_table" => "interact_with_cartography_table",
        "lectern" => "interact_with_lectern",
        "enchanting_table" => return None,
        s if s.ends_with("shulker_box") => "open_shulker_box",
        _ => return None,
    })
}

impl Server {
    /// Tool used to break: "used" statistic if the stack carries a tool.
    pub(crate) fn s9_tool_used(&mut self, tool: Option<&Stack>) {
        let Some(t) = tool else { return };
        if self.stack_tool(t).is_some() {
            self.award_stat("minecraft:used", &t.id, 1);
        }
    }

    /// Block broken with the right tool.
    pub(crate) fn s9_block_mined(&mut self, block: &str) {
        self.award_stat("minecraft:mined", block, 1);
    }

    /// Item wear: trigger, "broken" statistic.
    pub(crate) fn s9_item_damaged(&mut self, s: &Stack, new_damage: i32, broke: bool) {
        if new_damage != 0 {
            self.trig_durability(s, new_damage);
        }
        if broke {
            self.award_stat("minecraft:broken", &s.id, 1);
        }
    }

    /// Item picked up: count of the stack on the ground before pickup (even partial, like the game).
    pub(crate) fn s9_picked_up(&mut self, id: &str, count: i32) {
        self.award_stat("minecraft:picked_up", id, count);
    }

    /// Item thrown from the hand or the menu.
    pub(crate) fn s9_dropped(&mut self, s: &Stack) {
        if s.count > 0 {
            self.award_stat("minecraft:dropped", &s.id, s.count);
            self.award_custom("drop", 1);
        }
    }

    /// W8c: components of the stack applied to the placed block entity (contents of the
    /// Shulker box, name, banner patterns, bees, sherds, head profile…), before the reaction
    /// to the block placement.
    pub(crate) fn placed_components(&mut self, pos: [i32; 3], s: &Stack) {
        let op = self.can_use_game_master_blocks();
        // The only default of an item which is not what the block starts with: the four bricks of a pot.
        const FACES: &str = "minecraft:pot_decorations";
        let faces = match crate::items::component(s, FACES) {
            Some(_) => None,
            None => self.life.items.default_component(s, FACES).map(|v| crate::recipes::json_to_nbt(&v)),
        };
        let with_faces = faces.map(|faces| {
            let mut all = match &s.components {
                Some(Nbt::Compound(own)) => own.clone(),
                _ => Vec::new(),
            };
            all.push((FACES.to_owned(), faces));
            Nbt::Compound(all)
        });
        if let Some(comps) = with_faces.as_ref().or(s.components.as_ref())
            && let Some(id) =
                self.block_entity(pos).and_then(|b| b.get("id")).and_then(Nbt::as_str).map(str::to_owned)
            && let Some(be) = self.block_entity_mut(pos, &id)
        {
            crate::loot::be::apply(be, comps, op);
            self.reload_live_be(pos);
            // G6-F14: loaded like a block entity read, before the placement reaction: a copied
            // command block that becomes automatic schedules its first tick (the fresh block
            // entity was not automatic).
            if comps.get("minecraft:block_entity_data").is_some() {
                self.tech_loaded(pos); // state of a structure block copied with its mode
                self.cmdblock_loaded(pos, false);
            }
            // The block just placed reaches the other players with the broadcast; its update tag
            // (patterns, profile, text) follows it there. Sent now, it would come first and be
            // dropped.
            self.mark_block_changed(pos);
        }
    }

    /// Block used without an item (menu, bed): `default_block_use` and interaction statistic
    /// if a menu has just opened.
    pub(crate) fn s9_block_used(&mut self, pos: [i32; 3], block: &str, opened: bool) {
        if opened && let Some(st) = interact_stat(block) {
            self.award_custom(st, 1);
        }
        self.trig_default_block_use(pos);
    }

    /// Items crafted (results taken), grid used, recipes, station events.
    pub(crate) fn s9_menu_made(
        &mut self,
        made: &[(Stack, i32)],
        grid: &[Stack],
        crafted: &[usize],
        station: &[crate::stations::Ev],
    ) {
        for (s, n) in made {
            self.award_stat("minecraft:crafted", &s.id, *n);
        }
        let ids: Vec<String> =
            crafted.iter().filter_map(|&i| self.life.recipes.list.get(i).map(|r| r.id.clone())).collect();
        for id in ids {
            self.trig_recipe_crafted("minecraft:recipe_crafted", &id, grid);
        }
        for ev in station {
            use crate::stations::Ev::{Smithed, StoneCut};
            if let Smithed(Some(r), inputs) | StoneCut(Some(r), inputs) = ev {
                self.trig_recipe_crafted("minecraft:recipe_crafted", r, inputs);
            }
        }
    }

    /// Item consumed: "used" statistic, `consume_item`.
    pub(crate) fn s9_consumed(&mut self, s: &Stack) {
        self.award_stat("minecraft:used", &s.id, 1);
        self.trig_consume(s);
    }

    /// Bottles taken from a brewing stand: `brewed_potion`.
    pub(crate) fn s9_brewed(&mut self, taken: &[Stack]) {
        for s in taken {
            self.trig_brewed_potion(s);
        }
    }

    /// Item used (thrown, bucket, spawn egg…): "used" statistic.
    #[allow(dead_code)] // generic item use: no entry point yet
    pub(crate) fn s9_item_used(&mut self, s: &Stack) {
        self.award_stat("minecraft:used", &s.id, 1);
    }

    /// Enchantment at the table: statistic and `enchanted_item`.
    pub(crate) fn award_enchanted_item(&mut self, s: &Stack, cost: i32) {
        self.award_custom("enchant_item", 1);
        self.trig_enchanted_item(s, cost);
    }

    /// Current player's landed melee hit on its main target: damage dealt (health lost, in
    /// tenths) and weapon used. `player_hurt_entity` comes from the victim's hurt itself.
    pub(crate) fn s9_player_hit(&mut self, dealt: f32, weapon: Option<&Stack>) {
        if dealt > 0.0 {
            self.award_custom("damage_dealt", (dealt * 10.0).round() as i32);
        }
        if let Some(w) = weapon
            && self.life.items.stack_component(w, "minecraft:weapon").is_some()
        {
            self.award_stat("minecraft:used", &w.id, 1);
        }
    }

    /// `player_hurt_entity` for a hit of type `ty` from the current player on the other LAN player
    /// of entity id `victim`: damage received, after the shield, parried, as the victim's hurt
    /// reported them.
    pub(crate) fn s9_player_hurt_player(&mut self, victim: i32, ty: &str, original: f32, taken: f32, blocked: bool) {
        let dmg =
            Dmg { ty: ty.into(), source: Some(Who::E(E::Player)), direct: Some(Who::E(E::Player)), pos: Some(self.pos) };
        self.trig_player_hurt_entity(Some(Who::E(E::OtherPlayer(victim))), &dmg, original, taken, blocked);
    }

    /// The current player killed another player (`victim`: their score name): statistic,
    /// criteria `totalKillCount`, `playerKillCount`, `teamkill.<colour>` (victim's team),
    /// `killedByTeam.<colour>` (of the victim, killer's team), `player_killed_entity` (`ty`: type
    /// of the killing hit; `by`: its author, `striker` when it is a mob).
    fn s9_player_killed_player(&mut self, victim: &str, ty: &str, by: Option<Ent>, striker: Option<&Mob>) {
        self.award_custom("player_kills", 1);
        self.score_criteria_add("totalKillCount", 1);
        self.score_criteria_add("playerKillCount", 1);
        if !self.cmd.scores.objectives.is_empty() {
            if let Some(c) = self.cmd.scores.team_of(victim).and_then(|t| t.color.clone()) {
                self.score_criteria_add(&format!("teamkill.{c}"), 1);
            }
            if let Some(c) = self.cmd.scores.team_of(&self.name).and_then(|t| t.color.clone()) {
                self.criteria_update(&format!("killedByTeam.{c}"), victim, |v| v.wrapping_add(1));
            }
        }
        self.with_killing_blow(ty, by, striker, self.pos, |s, dmg| s.trig_killed(None, dmg));
    }

    /// Runs `award` with the damage that killed, as the kill criteria read it: its type, its author
    /// `by` and its direct entity (the projectile or the exploding entity of the blow, the author for
    /// a hit of its own), the victim at `pos`. An arrow, a trident or a fireball without an owner is
    /// its own author. `striker`: the mob `by`, when it may be out of the list (its own tick).
    fn with_killing_blow(
        &mut self,
        ty: &str,
        by: Option<Ent>,
        striker: Option<&Mob>,
        pos: [f64; 3],
        award: impl FnOnce(&mut Server, &Dmg<'_>),
    ) {
        let hit = self.proj.direct_hit.take();
        let author = striker.map(Who::Mob).or_else(|| by.map(|e| self.s8_who(e)));
        let own_hit = crate::loot::direct_of(ty) == Some(None);
        let direct = if own_hit { author } else { self.direct_entity_of(ty, by, hit.as_deref()).or(author) };
        let itself = matches!(ty, "minecraft:arrow" | "minecraft:trident" | "minecraft:unattributed_fireball");
        let source = author.or_else(|| direct.filter(|_| itself));
        award(self, &Dmg { ty: ty.to_owned(), source, direct, pos: Some(pos) });
        self.proj.direct_hit = hit;
    }

    /// Death of a mob: credit to the player who hurt it recently, itself or through its tamed wolf,
    /// in whatever world that player stands now.
    pub(crate) fn s9_mob_died(&mut self, m: &Mob, ty: &str, by: Option<Ent>) {
        let Some(seat) = self.credited_player(m).and_then(|e| self.seat_of_player(e)) else { return };
        // Display name taken from `m`: a mob that dies during its tick is out of the list, not
        // findable by its UUID.
        self.as_player(seat, |sv| {
            sv.in_players_world(|sv| {
                sv.s9_living_killed(m.kind.info().name, m.uuid, Who::Mob(m), m.pos(), &|s| s.mob_display(m), ty, by);
            });
        });
    }

    /// Kill of a non-player living entity credited to the player: statistics `mob_kills` and, when
    /// the player dealt the killing hit itself, `killed` (its type `kind`), criteria
    /// `totalKillCount`, `teamkill.<colour>` (victim's team), `killedByTeam.<colour>` scored by the
    /// victim (`uuid`, displayed as `shown`), then `player_killed_entity`.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn s9_living_killed(
        &mut self,
        kind: &str,
        uuid: u128,
        victim: Who<'_>,
        pos: [f64; 3],
        shown: &dyn Fn(&Self) -> rc_text::Component,
        ty: &str,
        by: Option<Ent>,
    ) {
        if by == Some(Ent::Player) {
            self.award_stat("minecraft:killed", kind, 1);
        }
        self.award_custom("mob_kills", 1);
        self.score_criteria_add("totalKillCount", 1);
        if !self.cmd.scores.objectives.is_empty() {
            let team = self.cmd.scores.team_of_uuid(uuid).and_then(|t| t.color.clone());
            if let Some(c) = team {
                self.score_criteria_add(&format!("teamkill.{c}"), 1);
            }
            // The victim scores `killedByTeam.<colour of the player's team>`: its name formatted
            // only then.
            let mine = self.cmd.scores.team_of(&self.name).and_then(|t| t.color.clone());
            if let Some(c) = mine {
                let name = crate::nbtio::uuid_text(uuid);
                let shown = shown(self);
                self.criteria_update_shown(&format!("killedByTeam.{c}"), &name, Some(&shown), |v| v.wrapping_add(1));
            }
        }
        self.with_killing_blow(ty, by, None, pos, |s, dmg| s.trig_killed(Some(victim), dmg));
    }

    /// A sculk catalyst took as charges the experience of `m`, which the player hurt last:
    /// `kill_mob_near_sculk_catalyst` with the killing blow.
    pub(crate) fn award_kill_near_catalyst(&mut self, m: &Mob, ty: &str, by: Option<Ent>) {
        self.with_killing_blow(ty, by, None, m.pos(), |s, dmg| s.trig_killed_near_catalyst(Some(Who::Mob(m)), dmg));
    }

    /// Damage received by the player: statistics in tenths (`taken`: the health lost), then
    /// `entity_hurt_player` with the damage received and the damage after the shield, before
    /// armor (`hit`), like the game.
    pub(crate) fn s9_player_hurt(&mut self, ty: &str, hit: (f32, f32), taken: f32, absorbed: f32, parried: Option<f32>) {
        // W8c: `damage_blocked_by_shield` (tenths of a point).
        if let Some(parried) = parried.filter(|p| *p < 3.402_823_5e37) {
            self.award_custom("damage_blocked_by_shield", (parried * 10.0).round() as i32);
        }
        if absorbed > 0.0 && absorbed < 3.402_823_5e37 {
            self.award_custom("damage_absorbed", (absorbed * 10.0).round() as i32);
        }
        if taken > 0.0 && taken < 3.402_823_5e37 {
            self.award_custom("damage_taken", (taken * 10.0).round() as i32);
        }
        let attacker = self.prog.attacker.take();
        let src = attacker.as_deref().map(Who::Mob);
        let dmg = Dmg { ty: ty.to_owned(), source: src, direct: src, pos: attacker.as_ref().map(|m| m.pos()) };
        self.trig_entity_hurt_player(&dmg, hit.0, hit.1, parried.is_some());
        self.prog.attacker = attacker;
    }

    /// Death of the player: statistics, scores, `entity_killed_player`. Like the game, the player
    /// who hurt it in the last 100 ticks, itself or through its tamed wolf, is credited before any
    /// mob (no mob either when that player is no longer in the game), and gets the kill unless it is
    /// the victim itself. A death credited to nobody triggers nothing.
    pub(crate) fn s9_player_died(&mut self, ty: &str) {
        let player_killer = self.recent_player_attacker();
        let killer = if player_killer.is_some() { None } else { self.mob_killer() };
        if let Some(k) = &killer {
            self.award_stat("minecraft:killed_by", k.kind.info().name, 1);
        }
        let player_killer = player_killer.and_then(|id| self.player_in_game(id));
        // The author of the killing hit itself: a mob, or a player (then the credited one).
        let striker = self.prog.attacker.clone();
        let by_player = striker.is_none() && self.prog.attacker_player.is_some();
        if let Some(e) = player_killer {
            self.award_stat("minecraft:killed_by", "minecraft:player", 1);
            if e != E::Player {
                let victim = self.name.clone();
                let by = striker.as_ref().map(|m| Ent::Mob(m.id)).or_else(|| by_player.then_some(Ent::Player));
                let id = self.ent_id(e);
                let _ = self.on_player_by_id(id, |sv| sv.s9_player_killed_player(&victim, ty, by, striker.as_deref()));
            }
        }
        self.award_custom("deaths", 1);
        self.reset_stat("minecraft:custom", "minecraft:time_since_death");
        self.reset_stat("minecraft:custom", "minecraft:time_since_rest");
        self.score_criteria_add("deathCount", 1);
        let player_killer = player_killer.filter(|&e| e != E::Player).map(Who::E);
        let Some(who) = killer.as_deref().map(Who::Mob).or(player_killer) else { return };
        let src = striker.as_deref().map(Who::Mob).or_else(|| player_killer.filter(|_| by_player));
        let dmg = Dmg { ty: ty.to_owned(), source: src, direct: src, pos: striker.as_ref().map(|m| m.pos()) };
        self.trig_player_killed(who, &dmg);
    }

    /// The mob credited with the player's death: the last one that hurt it at most 100 ticks ago
    /// (that of the killing hit, taken out of the list for its tick, is the damage source).
    fn mob_killer(&self) -> Option<Box<Mob>> {
        let (Ent::Mob(i), t) = self.mobs.player_hurt_by? else { return None };
        if self.mobs.player_ticks - t > 100 {
            return None;
        }
        let striker = self.prog.attacker.clone().filter(|m| m.id == i);
        striker.or_else(|| self.mobs.mob_ref_any(i).map(|m| Box::new(m.clone())))
    }

    /// Dimension change.
    pub(crate) fn s9_dimension(&mut self, from: &str, to: &str) {
        self.trig_changed_dimension(from, to);
    }

    /// The player falls asleep (successfully): statistic specific to the bed type; trigger only if
    /// the bed sets the respawn point (never the straw bed in the normal world).
    pub(crate) fn s9_slept(&mut self, straw: bool, sets_spawn: bool) {
        self.award_custom(if straw { "sleep_in_straw_bed" } else { "sleep_in_bed" }, 1);
        if sets_spawn {
            self.trig_simple("minecraft:slept_in_bed");
        }
    }

    /// Breeding: statistic and `bred_animals` for the player who fed the parent, otherwise for the
    /// one who fed the partner; a player gone from the game counts as none.
    pub(crate) fn s9_bred(&mut self, parent: &Mob, partner_id: i32, child: Option<&Mob>) {
        let of_partner = self.mobs.mob_ref_any(partner_id).and_then(|p| p.love_cause.as_deref().copied());
        let causes = [parent.love_cause.as_deref().copied(), of_partner];
        let Some(seat) = causes.into_iter().flatten().find_map(|u| self.seat_of_uuid(u)) else { return };
        self.as_player(seat, |s| {
            s.award_custom("animals_bred", 1);
            let partner = Who::E(E::Mob(partner_id));
            s.trig_bred(Who::Mob(parent), partner, child.map(Who::Mob));
        });
    }

    /// Trade completed with a merchant (result slot).
    pub(crate) fn s9_traded(&mut self, m: &Mob, result: &Stack) {
        self.award_custom("traded_with_villager", 1);
        self.trig_trade(Who::Mob(m), result);
    }

    /// Taming by the player.
    pub(crate) fn s9_tamed(&mut self, m: &Mob) {
        self.trig_tame(Who::Mob(m));
    }

    /// Interaction with an entity (`player_interacted_with_entity`), item before use.
    pub(crate) fn s9_entity_interact(&mut self, item: Option<&Stack>, m: &Mob) {
        self.trig_entity_interact(item, Who::Mob(m));
    }

    /// Container loot drawn by the player.
    pub(crate) fn s9_container_loot(&mut self, table: &str) {
        self.trig_container_loot(table);
    }
}
