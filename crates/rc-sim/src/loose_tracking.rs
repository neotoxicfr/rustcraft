//! Per-player tracking of the entities that are only shown and hidden (effect clouds, evoker fangs,
//! lightning bolts, fishing bobbers, ominous item spawners, primed TNT and falling blocks): each
//! player is given those within the range of their type whose chunk it holds, when it joins,
//! respawns or comes near, and loses them otherwise. Their own packets go to those who hold them.

use rc_client::{EntityEvent, Event};

use crate::lan::Audience;
use crate::mobs::track::{Observers, ShownFrom};
use crate::server::Server;

/// Who holds each entity tracked by distance (the mobs' own tracking keeps theirs), with its id:
/// vehicles, projectiles, bobbers, clouds, crystals, bolts, ominous item spawners, fangs, primed TNT
/// and falling blocks.
pub(crate) fn held_by_distance<'a>(
    carts: &'a mut crate::minecart::Carts,
    proj: &'a mut crate::projectiles::Projs,
    end: &'a mut crate::mobs::end::EndWorld,
    mounts: &'a mut crate::mobs::mounts::World,
    spawners: &'a mut crate::mobs::trial::SpawnerBlocks,
    fangs: &'a mut [crate::mobs::illagers::spells::Fangs],
    sims: &'a mut crate::blocks::entities::Entities,
) -> impl Iterator<Item = (i32, &'a mut Observers)> {
    let carts = carts.list.iter_mut().flatten().map(|c| (c.id, &mut c.track.observers));
    let projectiles = proj.list.iter_mut().map(|p| (p.id, &mut p.track.observers));
    let bobbers = proj.hooks.iter_mut().flatten().map(|h| (h.p.id, &mut h.p.track.observers));
    let clouds = proj.clouds.iter_mut().map(|c| (c.id, &mut c.observers));
    let crystals = end.crystals.iter_mut().map(|c| (c.id, &mut c.observers));
    let bolts = mounts.bolts.iter_mut().map(|b| (b.id, &mut b.observers));
    let fangs = fangs.iter_mut().map(|f| (f.id, &mut f.observers));
    let sims = sims.list.iter_mut().map(|e| (e.id, &mut e.observers));
    let all = carts.chain(projectiles).chain(bobbers).chain(clouds).chain(crystals).chain(bolts);
    all.chain(spawners.held_items()).chain(fangs).chain(sims)
}

impl Server {
    /// [`held_by_distance`] in the current world.
    pub(crate) fn held_by_distance(&mut self) -> impl Iterator<Item = (i32, &mut Observers)> {
        let mobs = &mut *self.mobs;
        held_by_distance(
            &mut self.carts,
            &mut self.proj,
            &mut mobs.end,
            &mut mobs.mounts,
            &mut mobs.spawners.blocks,
            &mut mobs.ill.fangs,
            &mut self.bs.entities,
        )
    }

    /// [`Server::update_observers`] of entity `id`: `give` sends it to the players that now see it.
    pub(crate) fn update_shown(
        &self,
        held: Observers,
        id: i32,
        at: Option<ShownFrom>,
        give: impl Fn(&Server),
    ) -> Observers {
        self.update_observers(held, at, |to, pair, _| {
            self.to_audience(to, || {
                if pair {
                    give(self);
                } else {
                    let _ = self.send(Event::Entity(EntityEvent::Remove(vec![id])));
                }
            });
        })
    }

    /// An event of an entity told to the players holding it.
    pub(crate) fn tell_holders(&self, held: Observers, e: Event) {
        if held.any() {
            self.to_audience(Audience::of(held), || {
                let _ = self.send(e);
            });
        }
    }

    /// Those who see the clouds, fangs, bolts, bobbers and ominous item spawners, brought up to date
    /// with the mobs' at the end of the entity tick.
    pub(crate) fn track_loose_entities(&mut self) {
        let mut clouds = std::mem::take(&mut self.proj.clouds);
        clouds.iter_mut().for_each(|c| self.cloud_show(c));
        self.proj.clouds = clouds;
        let mut fangs = std::mem::take(&mut self.mobs.ill.fangs);
        fangs.iter_mut().for_each(|f| self.fangs_show(f));
        self.mobs.ill.fangs = fangs;
        let mut bolts = std::mem::take(&mut self.mobs.mounts.bolts);
        bolts.iter_mut().for_each(|b| self.bolt_show(b));
        self.mobs.mounts.bolts = bolts;
        let mut hooks = std::mem::take(&mut self.proj.hooks);
        hooks.iter_mut().flatten().for_each(|h| self.hook_show(h));
        self.proj.hooks = hooks;
        self.track_ominous_items();
    }
}
