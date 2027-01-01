//! Suggestions computed by the server (`command_suggestion` → `command_suggestions`,
//! `commands.md` § 3.2): all children of the parent node at the cursor, providers specific to the
//! server for arguments marked `ask_server` (objectives, score holders, functions,
//! tags, storages, time marks…).

use std::sync::Arc;

use rc_client::Event;
use rc_commands::Tree;
use rc_commands::suggest::{Builder, Suggestions, Tooltip, fast_suggestions};
use rc_proto::nbt::Nbt;
use rc_packets::commands::{ArgType, CustomSuggestions, Kind};

use super::cmds_s9a::escape_if_required;
use crate::server::Server;

impl Server {
    /// Answer to a request (at most one per tick, the most recent). The packet counts the text in
    /// UTF-16 units, our own reading in characters.
    pub(crate) fn answer_suggestions(&mut self, tx: i32, text: &str) {
        let op = self.cmd.op;
        if op < 2 && text.encode_utf16().count() > 256 {
            return;
        }
        let sugg = self.compute_suggestions(text, op);
        if std::mem::take(&mut self.cmd.suggestions_failed) {
            return;
        }
        let units = |chars: usize| text.chars().take(chars).map(char::len_utf16).sum::<usize>() as i32;
        let (start, end) = (units(sugg.start), units(sugg.end));
        let list = sugg
            .list
            .iter()
            .take(1000)
            .map(|s| {
                let tip = match &s.tooltip {
                    Some(Tooltip::Key(k)) => Some(Nbt::Compound(vec![("translate".into(), Nbt::String(k.clone()))])),
                    _ => None,
                };
                (s.text.clone(), tip)
            })
            .collect();
        let _ = self.send(Event::CommandSuggestions(rc_packets::commands::ServerSuggestions {
            id: tx,
            start,
            length: end - start,
            list,
        }));
    }

    /// Complete suggestions at the end of the text.
    pub fn compute_suggestions(&mut self, text: &str, op: u8) -> Suggestions {
        let Some(lvl) = self.cmd.level(op) else { return Suggestions::default() };
        // The level's tree is shared; `RUSTCRAFT_OPT_SUGGESTFAST=0` copies it like before.
        let tree = if fast_suggestions() { Arc::clone(&lvl.tree) } else { Arc::new(Tree::clone(&lvl.tree)) };
        let input: Vec<char> = text.chars().collect();
        let src = rc_commands::parse::Source { restricted: true, selectors: op >= 2 };
        let parse = rc_commands::parse(&tree, &input, &self.cmd.data, src);
        let cursor = input.len();
        let (ctx, parent, start) = parse.ctx.suggestion_context(cursor);
        let start = start.min(cursor);
        // Arguments already read (for providers that depend on them: `tag … remove`).
        let read: Vec<(String, String)> = ctx
            .nodes
            .iter()
            .filter(|(id, _)| tree.node(*id).kind == Kind::Argument)
            .map(|(id, (a, b))| (tree.node(*id).name.clone(), input[*a..(*b).min(input.len())].iter().collect()))
            .collect();
        let path: Vec<String> = ctx
            .nodes
            .iter()
            .map(|(id, _)| {
                let n = tree.node(*id);
                if n.kind == Kind::Argument { format!("<{}>", n.name) } else { n.name.clone() }
            })
            .collect();
        let root_name = if ctx.root != tree.root { tree.node(ctx.root).name.clone() } else { String::new() };
        let mut all = Vec::new();
        for &child in &tree.node(parent).children {
            let n = tree.node(child);
            let mut b = Builder::new(&input, start);
            match n.kind {
                Kind::Literal => {
                    if rc_commands::parse::literal_suggested(&n.name, &b.remaining_lower) {
                        b.suggest(n.name.clone());
                    }
                }
                _ => {
                    let Some(ty) = &n.arg else { continue };
                    match &n.suggestions {
                        Some(CustomSuggestions::FromServer) => {
                            self.provider(&root_name, &path, &n.name, ty, &read, &mut b);
                        }
                        Some(id) => {
                            rc_commands::args::custom_suggestions(id, &mut b, &self.cmd.data);
                        }
                        None => {
                            if rc_commands::args::suggest(ty, &mut b, &self.cmd.data, src) {
                                self.type_suggestions(ty, &mut b);
                            }
                        }
                    }
                }
            }
            all.push(b.build());
        }
        Suggestions::merge(&input, all)
    }

    /// Suggestions of a type the client cannot compute alone.
    fn type_suggestions(&self, ty: &ArgType, b: &mut Builder<'_>) {
        match ty {
            ArgType::Objective => {
                let names: Vec<String> = self.cmd.scores.objectives.iter().map(|o| o.name.clone()).collect();
                b.suggest_matching(names);
            }
            ArgType::Resource(reg) | ArgType::ResourceSelector(reg) => {
                if let Some(e) = self.cmd.server_regs.get(reg) {
                    b.suggest_resources(e);
                }
            }
            _ => {}
        }
    }

    /// `ask_server` providers according to the command and the argument name.
    fn provider(
        &mut self,
        root: &str,
        path: &[String],
        name: &str,
        ty: &ArgType,
        read: &[(String, String)],
        b: &mut Builder<'_>,
    ) {
        let read_arg = |name: &str| read.iter().find(|(n, _)| n == name).map(|(_, v)| v.clone()).unwrap_or_default();
        let head = if root.is_empty() { path.first().map(String::as_str).unwrap_or("") } else { root };
        match (head, name) {
            ("trigger", "objective") => {
                let holder = self.name.clone();
                let names: Vec<String> = self
                    .cmd
                    .scores
                    .objectives
                    .iter()
                    .filter(|o| o.criteria == "trigger")
                    .filter(|o| self.cmd.scores.score(&holder, &o.name).is_some_and(|s| !s.locked))
                    .map(|o| o.name.clone())
                    .collect();
                b.suggest_matching(names);
            }
            (_, "name" | "function") if matches!(ty, ArgType::Function) => {
                let mut v: Vec<String> = self.cmd.function_tags.keys().map(|k| format!("#{k}")).collect();
                v.extend(self.cmd.functions.keys().cloned());
                b.suggest_resources(v);
            }
            ("tag", "name") => {
                let t = read_arg("targets");
                let src = self.player_source();
                let mut tags: Vec<String> =
                    self.arg_entities_opt(&src, &t).into_iter().flat_map(|e| self.ent_tags(e)).collect();
                tags.sort();
                tags.dedup();
                b.suggest_matching(tags);
            }
            // Modifiers of the attribute on the entity named, each id once.
            ("attribute", "id") => {
                let src = self.player_source();
                let target = read_arg("target");
                let attr = super::args::id(&read_arg("attribute"));
                let mut ids: Vec<String> = Vec::new();
                for e in self.arg_entities_opt(&src, &target) {
                    ids.extend(self.attr_all_mods(e, &attr).into_iter().map(|m| m.0));
                }
                ids.sort();
                ids.dedup();
                b.suggest_resources(ids);
            }
            // Triggers at least one of the holders may not use yet.
            ("scoreboard", "objective") if path.iter().any(|p| p == "enable") => {
                let src = self.player_source();
                let holders = self.arg_score_holders(&src, &read_arg("targets")).unwrap_or_default();
                let scores = &self.cmd.scores;
                let locked = |o: &str| holders.iter().any(|h| scores.score(h, o).is_none_or(|s| s.locked));
                let triggers = scores.objectives.iter().filter(|o| o.criteria == "trigger" && locked(&o.name));
                b.suggest_matching(triggers.map(|o| o.name.clone()).collect::<Vec<_>>());
            }
            ("advancement", "criterion") => {
                let id = super::args::id(&read_arg("advancement"));
                let tree = &self.prog.tree;
                if let Some(a) = tree.get(&id) {
                    b.suggest_matching(tree.list[a].criteria.iter().map(|c| c.name.clone()).collect::<Vec<_>>());
                }
            }
            // Recipes a book can hold.
            ("recipe", "recipe") => {
                let all = self.cmd.server_regs.get("minecraft:recipe").cloned().unwrap_or_default();
                let learnable =
                    |id: &String| self.life.pack.get("recipe", id).is_some_and(|v| !super::cmds_more::special(&v));
                b.suggest_resources(all.into_iter().filter(learnable).collect::<Vec<_>>());
            }
            ("random", "sequence") => {
                b.suggest_matching(self.life.seqs.names().cloned().collect::<Vec<_>>());
            }
            ("stopwatch", "id") => {
                b.suggest_resources(self.cmd.s9.stopwatches.keys().cloned().collect::<Vec<_>>());
            }
            ("execute", "id") if path.last().is_some_and(|p| p == "stopwatch") => {
                b.suggest_resources(self.cmd.s9.stopwatches.keys().cloned().collect::<Vec<_>>());
            }
            ("bossbar" | "execute", "id") => {
                b.suggest_resources(self.cmd.bars.iter().map(|x| x.id.clone()).collect::<Vec<_>>());
            }
            (_, "target" | "source") if matches!(ty, ArgType::ResourceLocation) => {
                let keys: Vec<String> = self.cmd.storage.keys().cloned().collect();
                b.suggest_resources(keys);
            }
            // Those of the clock the command is about: `time of <clock>`, or the dimension's.
            ("time", "timemarker" | "timeline") => {
                let named = read.iter().find(|(n, _)| n == "clock").map(|(_, v)| super::args::id(v));
                let own = || self.default_clock_of(&self.player_source().dim).map(str::to_owned);
                let Some(clock) = named.or_else(own) else { return };
                let v: Vec<String> = if name == "timeline" {
                    self.data.timelines.iter().filter(|t| t.clock == clock).map(|t| t.name.clone()).collect()
                } else {
                    let shown = self.cmd.time_markers.iter().filter(|m| m.show && m.clock == clock);
                    shown.map(|m| m.id.clone()).collect()
                };
                b.suggest_resources(v);
            }
            ("tick", "rate") => b.suggest_matching(["20"]),
            ("tick", "time") => {
                if path.iter().any(|p| p == "step") {
                    b.suggest_matching(["1t", "1s"]);
                } else {
                    b.suggest_matching(["60s", "1d", "3d"]);
                }
            }
            // Packs to enable: those the world's features allow; the others name a chosen pack.
            ("datapack", "name") if path.iter().any(|p| p == "enable") => {
                let ids: Vec<String> = self.packs_to_enable().iter().map(|p| escape_if_required(&p.id)).collect();
                b.suggest_matching(ids);
            }
            ("datapack", "name" | "existing") => {
                b.suggest_matching(self.cmd.packs.selected.iter().map(|id| escape_if_required(id)));
            }
            ("schedule", "function") if path.iter().any(|p| p == "clear") => {
                // The game reads each waiting id as an identifier: a tag (`#ns:path`) is none, the
                // whole request then fails and the client gets no answer.
                let names = self.cmd.scheduled.names();
                match names.iter().map(|n| super::schedule::identifier(n)).collect::<Option<Vec<_>>>() {
                    Some(ids) => b.suggest_resources(ids),
                    None => self.cmd.suggestions_failed = true,
                }
            }
            // G3-F06: test instances, the game's own ones shown without their namespace.
            ("test", "tests" | "test") => {
                let c = b.remaining_lower.clone();
                for t in &self.cmd.tests.tests {
                    if rc_commands::suggest::resource_matches(&c, &t.id) {
                        b.suggest(t.id.strip_prefix("minecraft:").unwrap_or(&t.id).to_owned());
                    }
                }
            }
            ("place", "template") => {
                if let Some(v) = self.cmd.server_regs.get("minecraft:structure") {
                    b.suggest_resources(v);
                }
            }
            _ => {
                // Score holders: online players and selectors.
                if matches!(ty, ArgType::ScoreHolder { .. } | ArgType::Entity { .. } | ArgType::GameProfile) {
                    let src = rc_commands::parse::Source { restricted: true, selectors: self.cmd.op >= 2 };
                    rc_commands::args::suggest(&ArgType::ScoreHolder { multiple: true }, b, &self.cmd.data, src);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The packet counts the text in UTF-16 units (a character outside the basic plane is two), in
    /// the answered range as in the 256 units a player without command rights may send.
    #[test]
    fn answers_count_utf16_units() {
        let (mut p, dir) = crate::tests_g3f13::open("suggest-utf16");
        let answer = |p: &mut crate::blocks::probe::Probe, op: u8, text: &str| {
            p.s.cmd.op = op;
            let _ = p.take_events();
            p.s.answer_suggestions(7, text);
            p.take_events().into_iter().find_map(|e| match e {
                Event::CommandSuggestions(s) => Some(s),
                _ => None,
            })
        };
        for before in ["/execute run ", "/execute if entity @e[nbt={CustomName:\"\u{1F600}\"}] run "] {
            let s = answer(&mut p, 4, &format!("{before}ti")).expect("answer");
            assert!(s.list.iter().any(|(t, _)| t == "time"), "{before}: {:?}", s.list);
            assert_eq!((s.start, s.length), (before.encode_utf16().count() as i32, 2), "{before}");
        }
        assert!(answer(&mut p, 0, &"\u{1F600}".repeat(128)).is_some(), "256 units are answered");
        assert!(answer(&mut p, 0, &"\u{1F600}".repeat(129)).is_none(), "258 units are ignored");
        crate::tests_g3f13::finish(p, dir);
    }
}
