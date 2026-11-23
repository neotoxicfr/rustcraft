//! S9: command predicates (`execute if predicate`, `advancements=` option of
//! selectors), simulated command block minecarts, `place`.

use rc_proto::nbt::Nbt;
use serde_json::Value;

use super::ents::E;
use super::src::{Fail, Origin, Src};
use super::{Parsed, R, Seg, args};
use crate::progress::pred::{Ctx, LocationsInSourceWorld, Who};
use crate::server::Server;
use crate::tr;

impl Server {
    /// `execute if predicate <predicate>`: named or inline predicate, "command" context
    /// (source entity, source position), read in the source's world. The source's entity is
    /// `this` wherever it lives, like the game: when it lives in another world, the conditions
    /// reading it are answered there first, the rest of the predicate here.
    pub(crate) fn command_predicate(&mut self, s: &Src, text: &str) -> Result<bool, Fail> {
        let t = text.trim();
        let (v, looped): (Value, _) = if t.starts_with('{') || t.starts_with('[') {
            let n = super::snbt::parse(t).map_err(|_| Fail(tr!("argument.nbt.expected.compound")))?;
            let v = super::cmds_s9b::nbt_to_json(&n);
            let looped = References::default().in_condition(self, &v);
            (v, looped)
        } else {
            let id = args::id(t);
            let Some(p) = self.life.pack.get("predicate", &id) else {
                return Err(Fail(tr!("argument.resource_or_id.failed_to_parse", id)));
            };
            let looped = References::default().in_named(self, id, &p);
            ((*p).clone(), looped)
        };
        // A predicate that names itself: the game refuses to load its pack (fatal problem of the
        // reload), so it is unknown there; read here, it would never end.
        if let Some(id) = looped {
            return Err(Fail(tr!("argument.resource_or_id.failed_to_parse", id)));
        }
        let origin = Some(s.pos);
        let elsewhere = s.entity.and_then(|e| self.other_world_holding(e).map(|world| (e, world.to_owned())));
        let answers_about_this = match elsewhere {
            Some((e, world)) => self.answers_about_this_in(&world, e, &v, origin),
            None => Vec::new(),
        };
        let ctx = Ctx { this: s.entity.map(Who::E), origin, answers_about_this: &answers_about_this, ..Ctx::default() };
        Ok(self.p_condition(&v, &ctx))
    }

    /// The conditions of predicate `v` reading `this` (entity `e`), answered in `world` where it
    /// lives, while the location parts of its entity properties (at the coordinates the entity has
    /// in its own world) and the location checks inside its value checks are read here, in the
    /// source's world: the game lends the source's world to the whole predicate. A location met
    /// unanswered is taken as true and the reading is done
    /// again once it is answered here: one visit of `world` when no location part is read, two in
    /// general (each round answers at least one new question, so the rounds end).
    fn answers_about_this_in(
        &mut self,
        world: &str,
        e: E,
        v: &Value,
        origin: Option<[f64; 3]>,
    ) -> Vec<crate::progress::pred::AnswerAboutThis> {
        let mut answered = Vec::new();
        loop {
            let (answers, unanswered) = self.in_world(world, |sv| {
                let asked = LocationsInSourceWorld { answered: std::mem::take(&mut answered), unanswered: Vec::new() };
                *sv.locations_in_source_world.borrow_mut() = Some(asked);
                let answers = sv.answers_about_this(v, &Ctx { this: Some(Who::E(e)), origin, ..Ctx::default() });
                let asked = sv.locations_in_source_world.take().unwrap_or_default();
                answered = asked.answered;
                (answers, asked.unanswered)
            });
            if unanswered.is_empty() {
                return answers;
            }
            for question in unanswered {
                let [x, y, z] = question.at;
                let answer = self.p_location(&question.predicate, x, y, z);
                answered.push((question, answer));
            }
        }
    }

    /// `advancements={…}` option of a selector, for an entity.
    pub(crate) fn selector_advancements(&self, list: &[(String, Value)], e: E) -> bool {
        if list.is_empty() {
            return true;
        }
        if e != E::Player {
            return false;
        }
        list.iter().all(|(id, want)| self.adv_predicate(id, want))
    }

    /// Activation of a command block minecart (the activation of a command block minecart →
    /// the execution of a command): "minecart" source at its position and its current rotation,
    /// level 2; success count written into its compound (`SuccessCount`).
    pub(crate) fn command_cart_perform(&mut self, id: i32, pos: [f64; 3], rot: [f32; 2]) {
        let Some(c) = self.cart_ref(id) else { return };
        let cmd = c.nbt.get("Command").and_then(Nbt::as_str).unwrap_or("").to_owned();
        if cmd.is_empty() || !self.rule("minecraft:command_blocks_work", true) {
            return;
        }
        let e = E::Other(id);
        let mut src = self.server_source();
        src.origin = Origin::Minecart(id);
        src.entity = Some(e);
        src.pos = pos;
        src.rot = rot;
        src.dim = self.dim.name.clone();
        src.level = 2;
        src.silent = false;
        src.name = "@".into();
        src.display = self.ent_display(e);
        self.cmd.successes = 0;
        let (ok, _) = self.perform(src, &cmd);
        let count = if ok { self.cmd.successes.max(1) } else { 0 };
        if let Some(c) = self.cart_mut(id) {
            crate::nbtio::set(&mut c.nbt, "SuccessCount", Nbt::Int(count));
        }
    }

    /// `place feature|structure|template|jigsaw`.
    pub(crate) fn cmd_place(&mut self, s: &Src, p: &Parsed, seg: &Seg) -> R {
        let kind = seg.path.get(1).map(String::as_str).unwrap_or("");
        match kind {
            "template" => self.place_template(s, p, seg),
            "feature" => self.place_feature_cmd(s, p, seg),
            "structure" => self.place_structure_cmd(s, p, seg),
            _ => self.place_jigsaw_cmd(s, p, seg),
        }
    }
}

/// Walk of the predicate names met from a condition, where its reading follows them: a name in a
/// condition's place, the terms of `inverted`, `any_of` and `all_of`, the name of `reference`, and
/// the conditions inside the inline numeric providers of the other conditions (`conditional`, the
/// cases of `number_dispatcher`). A named numeric provider is not followed.
#[derive(Default)]
struct References {
    /// Predicates being read, outermost first.
    open: Vec<String>,
    /// Predicates read to the end without meeting one of `open`.
    closed: Vec<String>,
}

impl References {
    /// The first predicate met again while it is being read, from condition `v`.
    fn in_condition(&mut self, sv: &Server, v: &Value) -> Option<String> {
        match v {
            Value::String(id) => self.in_reference(sv, id),
            Value::Array(terms) => terms.iter().find_map(|c| self.in_condition(sv, c)),
            Value::Object(o) => {
                let type_key = if o.contains_key("type") { "type" } else { "condition" };
                match o.get(type_key).and_then(Value::as_str).map(crate::resource_id::full_id).as_deref() {
                    Some("minecraft:inverted") => self.in_condition(sv, &v["term"]),
                    Some("minecraft:any_of" | "minecraft:all_of") => self.in_condition(sv, &v["terms"]),
                    Some("minecraft:reference") => self.in_reference(sv, v["name"].as_str().unwrap_or("")),
                    _ => o.iter().filter(|(k, _)| k.as_str() != type_key).find_map(|(_, f)| self.in_fields(sv, f)),
                }
            }
            _ => None,
        }
    }

    /// The same inside the fields of a condition or of an inline numeric provider: a `condition`
    /// field is a condition, the others are searched further.
    fn in_fields(&mut self, sv: &Server, v: &Value) -> Option<String> {
        match v {
            Value::Array(items) => items.iter().find_map(|x| self.in_fields(sv, x)),
            Value::Object(o) => o
                .iter()
                .find_map(|(k, f)| if k == "condition" { self.in_condition(sv, f) } else { self.in_fields(sv, f) }),
            _ => None,
        }
    }

    fn in_reference(&mut self, sv: &Server, id: &str) -> Option<String> {
        let id = args::id(id);
        if self.open.contains(&id) {
            return Some(id);
        }
        if self.closed.contains(&id) {
            return None;
        }
        let p = sv.life.pack.get("predicate", &id)?;
        self.in_named(sv, id, &p)
    }

    /// The first predicate met again from predicate `id` (content `p`), itself included.
    fn in_named(&mut self, sv: &Server, id: String, p: &Value) -> Option<String> {
        self.open.push(id);
        let looped = self.in_condition(sv, p);
        if let Some(id) = self.open.pop()
            && looped.is_none()
        {
            self.closed.push(id);
        }
        looped
    }
}

#[cfg(test)]
mod tests {
    use crate::blocks::probe::Probe;
    use crate::dims::NETHER;
    use crate::other_dimension_send_tests::{new_world, run};

    /// The value a server command returns, 0 when it fails (`execute if` finding nothing).
    fn count(p: &mut Probe, text: &str) -> i32 {
        let src = p.s.server_source();
        let (done, value) = p.s.perform(src, text);
        if done { value } else { 0 }
    }

    /// `f` on a thread with the server's stack, like the server thread: a predicate read through
    /// the loot engine across worlds goes deeper than a test thread's stack.
    fn on_server_thread(f: impl FnOnce() + Send + 'static) {
        std::thread::Builder::new()
            .stack_size(crate::server::SOLO_STACK)
            .spawn(f)
            .expect("thread")
            .join()
            .expect("world run")
    }

    /// Predicates that name each other (directly, through `inverted`, `reference`, or the condition
    /// of a numeric provider) are refused like an unknown predicate, `if` and `unless` alike: the
    /// game never loads a pack whose predicates call themselves. A predicate named twice without a
    /// loop still reads. The files are added after the world opened, so the commands name them
    /// from inline predicates (the command reader only knows the ids listed at opening). Before:
    /// the evaluation followed the loop until the stack overflowed.
    #[test]
    fn a_predicate_that_names_itself_is_refused() {
        on_server_thread(predicate_loops);
    }

    fn predicate_loops() {
        let (mut p, _dir) = new_world("predicate-loop");
        let pack = &mut p.s.life.pack;
        pack.insert_test_file("test:predicate/a", r#"{"condition":"minecraft:all_of","terms":["test:b"]}"#);
        pack.insert_test_file(
            "test:predicate/b",
            r#"{"condition":"minecraft:any_of","terms":[{"condition":"minecraft:inverted","term":"test:a"}]}"#,
        );
        pack.insert_test_file(
            "test:predicate/by_value",
            r#"{"condition":"minecraft:int_value_check","test":1,
                "value":{"type":"minecraft:conditional","condition":"test:by_value","on_true":1}}"#,
        );
        pack.insert_test_file(
            "test:predicate/twice",
            r#"{"condition":"minecraft:all_of","terms":["test:yes","test:yes"]}"#,
        );
        pack.insert_test_file(
            "test:predicate/yes",
            r#"{"condition":"minecraft:inverted","term":{"condition":"minecraft:killed_by_player"}}"#,
        );
        let refused = [
            "{condition:\"minecraft:all_of\",terms:[\"test:a\"]}",
            "{condition:\"minecraft:inverted\",term:\"test:b\"}",
            "{condition:\"minecraft:reference\",name:\"test:by_value\"}",
        ];
        for refused in refused {
            assert_eq!(count(&mut p, &format!("execute if predicate {refused}")), 0, "if {refused}");
            assert_eq!(count(&mut p, &format!("execute unless predicate {refused}")), 0, "unless {refused}");
        }
        let chain = "{condition:\"minecraft:all_of\",terms:[\"test:twice\",\"test:yes\"]}";
        assert_eq!(count(&mut p, &format!("execute if predicate {chain}")), 1, "a chain without a loop");
    }

    /// A location check inside a value check reads the SOURCE's world, like the game, which lends
    /// the source's world to the whole predicate: for the overworld pig under `in the_nether`, a
    /// conditional provider finds the Nether's gold block. Before: the value check was answered in
    /// the pig's world, where there is no gold.
    #[test]
    fn a_location_inside_a_value_check_reads_the_source_world() {
        on_server_thread(location_inside_a_value_check);
    }

    fn location_inside_a_value_check() {
        let (mut p, _dir) = new_world("value-check-location");
        run(&mut p, "execute in minecraft:the_nether run forceload add 0 0");
        p.s.in_world(NETHER, |s| s.load_now(&[(0, 0)]));
        run(&mut p, "summon minecraft:pig 20 70 0 {NoAI:1b,NoGravity:1b,Tags:[\"overworld\"]}");
        run(&mut p, "execute in minecraft:the_nether run setblock 0 70 0 minecraft:gold_block");
        let on_gold = "{condition:\"minecraft:location_check\",predicate:{block:{blocks:\"minecraft:gold_block\"}}}";
        let provider = format!("{{type:\"minecraft:conditional\",condition:{on_gold},on_true:1,on_false:0}}");
        let value = format!("{{condition:\"minecraft:int_value_check\",test:1,value:{provider}}}");
        let pig = "execute as @e[tag=overworld]";
        let from_nether = format!("{pig} in minecraft:the_nether positioned 0 70 0 if predicate {value}");
        assert_eq!(count(&mut p, &from_nether), 1, "the Nether's gold block");
        let from_overworld = format!("{pig} positioned 0 70 0 if predicate {value}");
        assert_eq!(count(&mut p, &from_overworld), 0, "no gold in the overworld");
    }
}
