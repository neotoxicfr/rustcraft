//! The words of a scene about items: what the player's client does in a menu or to a block, and draws
//! made again and again from known seeds. `tools/compare/reference.py` describes them;
//! `tools/extractor/reference/DataScenes.java` is the side of the official game.

use std::fmt::Write as _;

use rc_proto::nbt::Nbt;
use rc_proto::varint::write_varint;

use super::{LEVELS, SEED, Scene};
use crate::blocks::probe::state_string;
use crate::commands::ents::E;
use crate::menus::Src;
use crate::mobs::jrand::JRand;
use crate::player::Stack;

/// What these words keep between two lines.
#[derive(Default)]
pub(super) struct Kept {
    /// Number of the last entity before the draw.
    mark: i32,
    read: String,
    sequence: i32,
}

fn number<T: std::str::FromStr>(words: &[&str], i: usize) -> Result<T, String> {
    words.get(i).and_then(|w| w.parse().ok()).ok_or_else(|| "a number expected".into())
}

fn at(words: &[&str], from: usize) -> Result<[i32; 3], String> {
    Ok([number(words, from)?, number(words, from + 1)?, number(words, from + 2)?])
}

/// The words before `|`, then the actions after it.
fn actions(line: &str, count: usize) -> Result<(Vec<&str>, Vec<&str>), String> {
    let (head, actions) = line.split_once(" | ").ok_or("| and actions expected")?;
    let head: Vec<&str> = head.split_whitespace().collect();
    if head.len() != count {
        return Err(format!("{} words expected before |", count - 1));
    }
    Ok((head, actions.split(" ; ").map(str::trim).collect()))
}

impl Scene {
    /// False if the line is not one of these words.
    pub(super) fn play_data(&mut self, line: &str) -> Result<bool, String> {
        let w: Vec<&str> = line.split_whitespace().collect();
        let link = &self.session.link;
        let ids = self.s.peer.ids();
        let sent = match w[0] {
            "rolls" => {
                let (head, actions) = actions(line, 4)?;
                self.rolls(head[1], head[2], number(&head, 3)?, "", &actions)?;
                return Ok(true);
            }
            "states" => {
                let (head, actions) = actions(line, 5)?;
                let known = self.s.data.states.len() as u32;
                for id in number(&head, 3)?..=number::<u32>(&head, 4)?.min(known - 1) {
                    let text = state_string(&self.s, id);
                    let name = text.trim_start_matches("minecraft:");
                    let field = format!("{}/{}", head[1], name.split('[').next().unwrap_or(name));
                    self.rolls(&field, name, number(&head, 2)?, &text, &actions)?;
                }
                return Ok(true);
            }
            "useon" => {
                self.kept.sequence += 1;
                link.send_use_item_on(at(&w, 1)?, 1, [0.5, 1.0, 0.5], false, self.kept.sequence)
            }
            "use" => {
                self.kept.sequence += 1;
                link.send_use_item(i32::from(w[1] == "off"), self.kept.sequence, self.s.yaw, self.s.pitch)
            }
            "interact" => link.send_interact(self.kept.mark + number::<i32>(&w, 1)?, 0, [0.0, 0.5, 0.0], false),
            "break" => {
                self.s.player_destroy_block(at(&w, 1)?);
                Ok(())
            }
            "put" => {
                let item = line.splitn(3, ' ').nth(2).ok_or("an item expected")?;
                let (slot, line) = (number(&w, 1)?, format!("item replace entity @a hotbar.8 with {item}"));
                self.play_line(&line)?;
                return self.click(slot, 8, 2).map(|()| true);
            }
            "click" => return self.click(number(&w, 1)?, number(&w, 2)?, number(&w, 3)?).map(|()| true),
            "button" => {
                let (window, button) = (self.s.current_window(), number::<i32>(&w, 1)?);
                link.send_raw(ids.container_button_click, |b| {
                    write_varint(b, window);
                    write_varint(b, button);
                })
            }
            "rename" => {
                let name = line.split_once(' ').map_or("", |(_, name)| name);
                link.send_raw(ids.rename_item, |b| {
                    write_varint(b, name.len() as i32);
                    b.extend_from_slice(name.as_bytes());
                })
            }
            "close" => link.send_container_close(self.s.current_window()),
            "xpseed" => {
                self.s.life.vit.xp_seed = number(&w, 1)?;
                Ok(())
            }
            "show" => {
                let shown = self.shown();
                if w.len() == 1 {
                    let _ = write!(self.kept.read, " | {shown}");
                } else {
                    self.line(w[1], w[2], 0, 0, &shown);
                }
                Ok(())
            }
            "contents" => {
                let held = self.contents(at(&w, 3)?);
                self.line(w[1], w[2], 0, 0, &held);
                Ok(())
            }
            "read" => {
                let held = self.contents(at(&w, 1)?);
                let _ = write!(self.kept.read, " at {held}");
                Ok(())
            }
            // The next draw of the level: what was done before drew as many times on both sides.
            "drawn" => {
                let next = self.s.life.rng.next_int();
                let _ = write!(self.kept.read, " next {next}");
                Ok(())
            }
            // The bobber at rest there, its own randomness taken from the level's.
            "bob" => {
                let at = [number(&w, 1)?, number(&w, 2)?, number(&w, 3)?];
                let seed = self.s.life.rng.next_int();
                let hook = self.s.own_hook_mut().ok_or("no bobber")?;
                hook.p.rng = JRand::new(i64::from(seed));
                hook.p.pos = at;
                hook.p.vel = [0.0; 3];
                Ok(())
            }
            "bite" => {
                let (mut waited, most) = (0, number::<i32>(&w, 1)?);
                while waited < most && self.s.own_hook().is_some_and(|h| h.nibble <= 0) {
                    self.play_line("settle 1")?;
                    waited += 1;
                }
                let _ = write!(self.kept.read, " waited {waited}");
                Ok(())
            }
            _ => return Ok(false),
        };
        sent.map_err(|e| e.to_string())?;
        self.deliver();
        Ok(true)
    }

    /// The server reads at once what the client has sent.
    fn deliver(&mut self) {
        while let Ok(packet) = self.s.peer.packets.try_recv() {
            self.s.join_light(crate::light_async::Site::Packets);
            self.s.dispatch_packet(&packet);
        }
    }

    fn click(&mut self, slot: i16, button: i8, mode: i32) -> Result<(), String> {
        let open = self.s.life.menu.as_ref();
        let (window, state) = open.map_or((0, self.s.life.inv_menu.state), |m| (m.window, m.state));
        self.session
            .link
            .send_container_click(window, state, slot, button, mode, &[], None)
            .map_err(|e| e.to_string())?;
        self.deliver();
        Ok(())
    }

    /// The same actions drawn from the seeds 1 to `count`: what each one brings into the world, a line for
    /// those which follow each other and bring the same.
    fn rolls(&mut self, field: &str, name: &str, count: i32, state: &str, actions: &[&str]) -> Result<(), String> {
        let mut last: Option<(i32, String)> = None;
        for n in 1..=count {
            SEED.set(Some(n.into()));
            LEVELS.with_borrow_mut(|l| l.iter_mut().for_each(|(_, r)| *r = JRand::new(n.into())));
            self.s.life.seqs.clear(Some((n, false, true)));
            self.kept.mark = self.s.next_entity;
            self.kept.read.clear();
            for action in actions {
                self.play_line(&action.replace("%n", &n.to_string()).replace("%s", state))?;
            }
            let value = self.brought() + &self.kept.read;
            self.session.events.try_iter().for_each(drop);
            match &last {
                Some((_, same)) if *same == value => {}
                Some((first, other)) => {
                    let (first, other) = (*first, other.clone());
                    self.line(field, name, first, n - 1, &other);
                    last = Some((n, value));
                }
                None => last = Some((n, value)),
            }
        }
        if let Some((first, value)) = last {
            self.line(field, name, first, count, &value);
        }
        Ok(())
    }

    /// What entered the world since the mark, then taken out of it: the items in their order, the
    /// experience, the other entities.
    fn brought(&mut self) -> String {
        let s = &mut self.s;
        let new: Vec<E> =
            s.all_ents().into_iter().filter(|&e| e != E::Player && s.ent_id(e) > self.kept.mark).collect();
        let (mut items, mut xp) = (Vec::new(), 0);
        for e in new {
            match e {
                E::Item(id) => {
                    items.extend(s.life.drops.iter().find(|d| d.id == id).map(|d| stack_text(&d.stack)));
                }
                E::Orb(id) => xp += s.life.orbs.iter().find(|o| o.id == id).map_or(0, |o| o.value * o.count),
                // One which is dying is out of the game already.
                E::Other(id) if s.deco_nbt(id).is_some() && !s.living_deco_alive(id) => {}
                _ => items.push(format!("({})", s.ent_type(e).trim_start_matches("minecraft:"))),
            }
            s.ent_discard(e);
        }
        // Those which are dying are no longer of the list.
        for m in s.mobs.list.iter_mut().filter(|m| m.id > self.kept.mark) {
            m.removed = true;
        }
        let items = if items.is_empty() { "nothing".to_owned() } else { items.join(" ") };
        if xp == 0 { items } else { format!("{items} xp {xp}") }
    }

    /// What the menu holds besides the player's own slots, its numbers, the stack held by the cursor, the
    /// one in the main hand and the level.
    fn shown(&self) -> String {
        let menu = self.s.life.menu.as_ref().unwrap_or(&self.s.life.inv_menu);
        let own = self.s.life.menu.is_none();
        let mut said = Vec::new();
        for (i, slot) in menu.slots.iter().enumerate() {
            // The player's own menu begins with its grid.
            if (!matches!(slot.src, Src::Inv(_)) || own && i < 5)
                && let Some(stack) = menu.get(&self.s.slots, i)
            {
                said.push(format!("{i}={}", stack_text(stack)));
            }
        }
        said.extend(menu.data.iter().map(i32::to_string));
        said.extend(menu.carried.as_ref().map(|c| format!("carried {}", stack_text(c))));
        said.extend(self.s.slots[36 + self.s.held as usize].as_ref().map(|held| format!("hand {}", stack_text(held))));
        format!("{} level {}", said.join(" "), self.s.life.vit.xp_level)
    }

    fn contents(&self, p: [i32; 3]) -> String {
        match self.s.data_of_block(p) {
            Some(Nbt::Compound(mut fields)) => {
                fields.retain(|(key, _)| !["id", "x", "y", "z"].contains(&key.as_str()));
                // The game writes this one even when it holds nothing.
                fields.retain(|(key, v)| key != "components" || !matches!(v, Nbt::Compound(c) if c.is_empty()));
                nbt_text(&Nbt::Compound(fields))
            }
            _ => "nothing".into(),
        }
    }

    fn line(&mut self, field: &str, name: &str, first: i32, last: i32, value: &str) {
        let _ = writeln!(self.out, "{} t {field} {name} {first} {last} {value}", self.tick);
    }
}

// ---- texts, the same on both sides whatever the order in which things are kept ----

fn stack_text(s: &Stack) -> String {
    let mut held = s.components.clone();
    if let Some(Nbt::Compound(fields)) = &mut held {
        // What a table will do to a map: the game never writes it.
        fields.retain(|(key, _)| key != "minecraft:map_post_processing");
    }
    let held = held.filter(|c| !matches!(c, Nbt::Compound(fields) if fields.is_empty()));
    format!("{}*{}{}", s.id, s.count, held.as_ref().map(nbt_text).unwrap_or_default())
}

fn nbt_text(value: &Nbt) -> String {
    fn list<T: ToString>(kind: &str, values: impl Iterator<Item = T>) -> String {
        format!("{kind}[{}]", values.map(|v| v.to_string()).collect::<Vec<_>>().join(","))
    }
    match value {
        Nbt::Compound(fields) => {
            let mut fields: Vec<_> = fields.iter().map(|(key, v)| (key, nbt_text(v))).collect();
            fields.sort();
            let fields: Vec<_> = fields.into_iter().map(|(key, v)| format!("{key}:{v}")).collect();
            format!("{{{}}}", fields.join(","))
        }
        Nbt::List(l) => list("", l.iter().map(nbt_text)),
        Nbt::ByteArray(a) => list("B", a.iter().map(|b| *b as i8)),
        Nbt::IntArray(a) => list("I", a.iter()),
        Nbt::LongArray(a) => list("L", a.iter()),
        Nbt::String(s) => quoted(s),
        Nbt::Byte(n) => format!("{n}b"),
        Nbt::Short(n) => format!("{n}s"),
        Nbt::Int(n) => n.to_string(),
        Nbt::Long(n) => format!("{n}L"),
        Nbt::Float(n) if f64::from(*n) == f64::from(*n as i32) => format!("{}f", *n as i32),
        Nbt::Float(n) => format!("{:08x}f", n.to_bits()),
        Nbt::Double(n) if *n == f64::from(*n as i32) => format!("{}d", *n as i32),
        Nbt::Double(n) => format!("{:016x}d", n.to_bits()),
    }
}

fn quoted(text: &str) -> String {
    let mut s = String::from("\"");
    for c in text.chars() {
        if matches!(c, '"' | '\\') {
            s.push('\\');
        }
        if c < ' ' {
            let _ = write!(s, "\\u{:04x}", c as u32);
        } else {
            s.push(c);
        }
    }
    s + "\""
}
