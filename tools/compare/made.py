"""Lines of scenes written from the data of the installed game, which never enter the repository: a line
`every WHAT` of a scene of `scenes/` stands for them (development tool, `tools/compare/README.md`).

    python -I tools/compare/made.py SCENE      shows the scene as it is played

The words of the lines written: `reference.py`. The subject of each line of a record is that of the data
(`shaped/oak_boat`, `loot/blocks/stone`), and its case what is tried with it.
"""

import functools
import itertools
import json
import sys
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools/extractor/datafix_oracle"))
import oracle  # noqa: E402

# Where the block used stands, beside the player.
HERE = "0 -60 2"
DYES = "white orange magenta light_blue yellow lime pink gray light_gray cyan purple blue brown green red black".split()
NAMED = 'custom_name="A"'


class Data:
    """The data files of the game, by their names without `minecraft:`."""

    def __init__(self):
        with zipfile.ZipFile(oracle.classpath(oracle.game_dir(), oracle.game_version())[0]) as jar:
            self.files = {
                name.removeprefix("data/minecraft/").removesuffix(".json"): jar.read(name)
                for name in jar.namelist()
                if name.startswith("data/minecraft/") and name.endswith(".json") and "/datapacks/" not in name
            }

    def folder(self, name: str) -> dict[str, dict]:
        return {k.removeprefix(name + "/"): json.loads(v) for k, v in sorted(self.files.items()) if k.startswith(name + "/")}

    def recipes(self, *kinds: str) -> dict[str, dict]:
        return {k: r for k, r in self.folder("recipe").items() if short(r["type"]) in kinds}

    def tag(self, name: str, kind: str = "item") -> list[str]:
        found = []
        for value in json.loads(self.files[f"tags/{kind}/{short(name)}"])["values"]:
            value = value["id"] if isinstance(value, dict) else value
            found += self.tag(value[1:], kind) if value.startswith("#") else [short(value)]
        return list(dict.fromkeys(found))

    def items(self, ingredient) -> list[str]:
        """What an ingredient accepts: an item, a tag or a list."""
        given = [ingredient] if isinstance(ingredient, str) else ingredient
        return [i for g in given for i in (self.tag(g[1:]) if g.startswith("#") else [short(g)])]


def short(name: str) -> str:
    return name.removeprefix("minecraft:")


@functools.cache
def data() -> Data:
    return Data()


@functools.cache
def expanded(text: str) -> str:
    """The scene with what its lines `every` stand for."""
    lines = []
    for line in text.splitlines():
        word, _, what = line.strip().partition(" ")
        if word == "every":
            name, *words = what.split()
            if name not in EVERY:
                raise SystemExit(f"every {name}: expected {', '.join(EVERY)}")
            lines += EVERY[name](*words)
        else:
            lines.append(line)
    return "\n".join(lines) + "\n"


# ---- crafting ----


def craft(subject: str, case: str, cells: dict[int, str], small: bool = False) -> list[str]:
    """Items put in the grid, the result taken once: what is shown before and after."""
    return [
        "clear @a",
        *([] if small else [f"useon {HERE}"]),
        *(f"put {slot} {item}" for slot, item in sorted(cells.items())),
        f"show {subject} {case}",
        "click 0 0 0",
        f"show {subject} {case}/taken",
        "close",
    ]


def pattern(recipe: dict, option: int) -> list[list[str | None]]:
    """The rows of a shaped recipe, each ingredient by the one of its items of this rank."""
    keys = {key: data().items(value) for key, value in recipe["key"].items()}
    width = max(map(len, recipe["pattern"]))
    return [[None if c == " " else keys[c][option % len(keys[c])] for c in row.ljust(width)] for row in recipe["pattern"]]


def placed(rows: list[list[str | None]], side: int, dx: int = 0, dy: int = 0) -> dict[int, str]:
    return {1 + (y + dy) * side + x + dx: item for y, row in enumerate(rows) for x, item in enumerate(row) if item}


def shaped(small: str = "") -> list[str]:
    side, lines = 2 if small else 3, []
    for name, recipe in data().recipes("crafting_shaped").items():
        options = max(len(data().items(value)) for value in recipe["key"].values())
        rows = pattern(recipe, 0)
        height, width = len(rows), len(rows[0])
        if max(height, width) > side:
            continue
        cases = {}
        if not small:
            cases = {f"option{i}": placed(pattern(recipe, i), side) for i in range(1, options)}
        for dy, dx in itertools.product(range(side - height + 1), range(side - width + 1)):
            cases[f"at{dx}{dy}"] = placed(rows, side, dx, dy)
        cases["mirrored"] = placed([row[::-1] for row in rows], side)
        whole = placed(rows, side)
        cases["less"] = dict(list(whole.items())[1:])
        if empty := [slot for slot in range(1, side * side + 1) if slot not in whole]:
            cases["more"] = {**whole, empty[-1]: "dirt"}
        cases["twice"] = {slot: f"{item} 2" for slot, item in whole.items()}
        for case, cells in cases.items():
            lines += craft(f"shaped/{name}", case, cells, bool(small))
    return lines


def shapeless(small: str = "") -> list[str]:
    side, lines = 2 if small else 3, []
    for name, recipe in data().recipes("crafting_shapeless").items():
        options = [data().items(i) for i in recipe["ingredients"]]
        size = len(options)
        if size > side * side:
            continue
        first = [o[0] for o in options]
        cases = {}
        if not small:
            cases = {f"option{i}": [o[i % len(o)] for o in options] for i in range(1, max(map(len, options)))}
        cases |= {"ordered": first, "reversed": first[::-1], "less": first[1:], "twice": [f"{i} 2" for i in first]}
        if size < side * side:
            cases |= {"last": [None] * (side * side - size) + first, "more": [*first, "dirt"]}
        for case, items in cases.items():
            lines += craft(f"shapeless/{name}", case, {i + 1: item for i, item in enumerate(items) if item}, bool(small))
    return lines


STAR = 'firework_star[firework_explosion={shape:"star",colors:[I;255],fade_colors:[I;65280],has_trail:1b}]'
LAYER = '{pattern:"creeper",color:"red"}'


def special() -> list[str]:
    """The recipes whose result depends on what the items carry."""
    d, lines = data(), []

    def add(subject: str, case: str, *items: str):
        lines.extend(craft(subject, case, {i + 1: item for i, item in enumerate(items) if item}))

    # The first map of the world.
    lines += ["clear @a", "item replace entity @a hotbar.0 with map", "use main", "clear @a"]
    drawn = "filled_map[map_id=0]"
    for name, r in d.recipes("crafting_transmute").items():
        inputs, material = [drawn if i == "filled_map" else i for i in d.items(r["input"])], d.items(r["material"])[0]
        for i, item in enumerate(inputs):
            add(f"transmute/{name}", f"input{i}", item, material)
        for count in range(2, 9):
            add(f"transmute/{name}", f"materials{count}", inputs[0], *[material] * count)
        add(f"transmute/{name}", "last", material, inputs[0])
        add(f"transmute/{name}", "two-inputs", inputs[0], inputs[0], material)
        carrying = f"filled_map[{NAMED},map_id=0]" if inputs[0] == drawn else f'{inputs[0]}[{NAMED},lore=["b"]]'
        add(f"transmute/{name}", "carried", carrying, material)
    held = {"white_shulker_box": 'container=[{slot:3,item:{id:"stone",count:5}}]', "bundle": 'bundle_contents=[{id:"stone",count:5}]'}
    for item, dye in itertools.product(held, DYES):
        add(f"transmute/{dye}_{item.removeprefix('white_')}", "filled", f"{item}[{held[item]}]", f"{dye}_dye")
    for name, r in d.recipes("crafting_dye").items():
        for i, target in enumerate(d.items(r["target"])):
            for dye in d.items(r["dye"]):
                add(f"dye/{name}", f"{i}/{dye}", target, dye)
            for one, two in itertools.combinations(DYES, 2):
                add(f"dye/{name}", f"{i}/{one}+{two}", target, f"{one}_dye", f"{two}_dye")
            add(f"dye/{name}", f"{i}/eight", target, *[f"{c}_dye" for c in DYES[:8]])
            add(f"dye/{name}", f"{i}/again", f"{target}[dyed_color=1193046,damage=3,{NAMED}]", "red_dye")
            add(f"dye/{name}", f"{i}/again-two", "blue_dye", f"{target}[dyed_color=16711422]", "red_dye")
            add(f"dye/{name}", f"{i}/two-targets", target, target, "red_dye")
            add(f"dye/{name}", f"{i}/no-dye", target, "stone")
    for name, r in d.recipes("crafting_special_bannerduplicate").items():
        banner = d.items(r["banner"])[0]
        for count in (0, 1, 6, 7):
            add(f"banner/{name}", f"layers{count}", f"{banner}[banner_patterns=[{','.join([LAYER] * count)}]]", banner)
        full = f"{banner}[banner_patterns=[{LAYER}],{NAMED}]"
        add(f"banner/{name}", "last", banner, full)
        add(f"banner/{name}", "both", full, full)
        add(f"banner/{name}", "colors", full, "white_banner" if banner != "white_banner" else "black_banner")
        add(f"banner/{name}", "three", full, banner, banner)
    for generation in range(4):
        written = f'written_book[written_book_content={{title:"T",author:"A",generation:{generation},pages:["p"]}}]'
        for count in (0, 1, 3, 8):
            add("book_cloning", f"generation{generation}/{count}", written, *["writable_book"] * count)
        add("book_cloning", f"generation{generation}/two", written, written, "writable_book")
    add("book_cloning", "written", 'written_book[written_book_content={title:"T",author:"A",pages:["p"]}]', 'writable_book[writable_book_content={pages:["q"]}]')
    faces = d.tag("decorated_pot_ingredients")
    for i, item in enumerate(faces):
        add("decorated_pot", item, None, item, None, faces[(i + 1) % len(faces)], None, faces[(i + 2) % len(faces)], None, "brick")
        add("decorated_pot", f"{item}/same", None, item, None, item, None, item, None, item)
    add("decorated_pot", "less", None, "brick", None, "brick", None, "brick")
    for powder, stars in itertools.product(range(5), range(6)):
        if powder + stars < 9:
            add("firework_rocket", f"powder{powder}/stars{stars}", "paper", *["gunpowder"] * powder, *[STAR] * stars)
    add("firework_rocket", "plain-star", "firework_star", "paper", "gunpowder")
    add("firework_rocket", "two-papers", "paper", "paper", "gunpowder")
    star = next(iter(d.recipes("crafting_special_firework_star").values()))
    shapes = [None, *(i for s in star["shapes"].values() for i in d.items(s))]
    for shape, extras in itertools.product(shapes, ([], ["diamond"], ["glowstone_dust"], ["diamond", "glowstone_dust"])):
        add("firework_star", "/".join([shape or "ball", *extras]), "gunpowder", "red_dye", *extras, *([shape] if shape else []))
    for count in range(9):
        add("firework_star", f"dyes{count}", *[f"{c}_dye" for c in DYES[:count]], "gunpowder")
        add("firework_star_fade", f"dyes{count}", STAR, *[f"{c}_dye" for c in DYES[:count]])
    add("firework_star", "two-shapes", "gunpowder", "red_dye", "feather", "fire_charge")
    add("firework_star", "two-diamonds", "gunpowder", "red_dye", "diamond", "diamond")
    add("firework_star_fade", "plain", "firework_star", "red_dye")
    add("firework_star_fade", "two", STAR, STAR, "red_dye")
    for potion in sorted({short(r["input"]["potion_contents"]["potions"]) for r in d.recipes("brewing").values()}):
        add("tipped_arrow", potion, *["arrow"] * 4, f'lingering_potion[potion_contents="{potion}"]', *["arrow"] * 4)
    mixed = 'lingering_potion[potion_contents={custom_color:255,custom_effects:[{id:"speed",duration:60}]}]'
    add("tipped_arrow", "custom", *["arrow"] * 4, mixed, *["arrow"] * 4)
    add("tipped_arrow", "misplaced", mixed, *["arrow"] * 8)
    add("tipped_arrow", "less", *["arrow"] * 4, mixed, *["arrow"] * 3)
    add("map_extending", "scale", *["paper"] * 4, drawn, *["paper"] * 4)
    add("map_extending", "unknown", *["paper"] * 4, "filled_map[map_id=99]", *["paper"] * 4)
    add("map_extending", "less", *["paper"] * 4, drawn, *["paper"] * 3)
    for item in wearing():
        add("repair_item", item, f"{item}[damage=20]", f"{item}[damage=25]")
    for one, two in ((0, 0), (0, 30), (30, 30), (58, 1), (58, 58), (59, 1)):
        add("repair_item", f"damage{one}+{two}", f"wooden_pickaxe[damage={one}]", f"wooden_pickaxe[damage={two}]")
    add("repair_item", "three", *["wooden_pickaxe[damage=50]"] * 3)
    add("repair_item", "other", "wooden_pickaxe[damage=50]", "stone_pickaxe[damage=50]")
    curses = 'enchantments={"vanishing_curse":1,"sharpness":3,"binding_curse":1}'
    add("repair_item", "enchanted", f"iron_sword[damage=50,{curses},{NAMED}]", "iron_sword[damage=9,enchantments={vanishing_curse:1}]")
    add("repair_item", "unbreakable", "iron_sword[damage=50,unbreakable={}]", "iron_sword[damage=9]")
    add("repair_item", "larger", "iron_sword[damage=50,max_damage=900]", "iron_sword[damage=9]")
    for banner in d.tag("banners"):
        add("shield_decoration", banner, "shield", f"{banner}[banner_patterns=[{LAYER}]]")
        add("shield_decoration", f"{banner}/plain", banner, "shield")
    add("shield_decoration", "worn", f"shield[damage=30,enchantments={{unbreaking:3}},{NAMED}]", f"red_banner[banner_patterns=[{LAYER}]]")
    add("shield_decoration", "decorated", f"shield[banner_patterns=[{LAYER}]]", "red_banner")
    add("shield_decoration", "based", 'shield[base_color="red"]', "white_banner")
    return lines


def wearing() -> list[str]:
    """The tools and armours which wear out."""
    return sorted(data().tag("enchantable/durability"))


def crafter() -> list[str]:
    """Each crafting recipe once more, in a crafter which gets a signal."""
    d, lines = data(), []
    for name, recipe in d.recipes("crafting_shaped", "crafting_shapeless").items():
        if "key" in recipe:
            cells = placed(pattern(recipe, 0), 3)
        else:
            cells = {i + 1: d.items(g)[0] for i, g in enumerate(recipe["ingredients"])}
        held = ",".join(f'{{Slot:{slot - 1}b,id:"minecraft:{item}",count:1}}' for slot, item in sorted(cells.items()))
        lines.append(
            f"rolls crafter/{name} signal 1 | setblock {HERE} crafter[orientation=up_north]{{Items:[{held}]}} ; "
            f"setblock 0 -60 3 redstone_block ; settle 5 ; read {HERE} ; setblock 0 -60 3 air"
        )
    return lines


# ---- cooking, brewing ----


def box(count: int) -> list[tuple[int, int, int]]:
    """Places for as many blocks, away from each other."""
    return list(itertools.islice(((x, y, z) for y in range(-60, 0, 3) for z in range(4, 14, 2) for x in range(-14, 15, 2)), count))


COOKERS = {"smelting": "furnace", "blasting": "blast_furnace", "smoking": "smoker"}


def cooking(kind: str) -> list[str]:
    """Each thing cooked in its own block, two in a row, looked at the tick before each end and at each end."""
    asked = [(name, r, item) for name, r in data().recipes(kind).items() for item in data().items(r["ingredient"])]
    times = {r["cookingtime"] for _, r, _ in asked}
    lines, places = [], box(len(asked))
    for (x, y, z), (_, _, item) in zip(places, asked):
        held = f'{{Slot:0b,id:"minecraft:{item}",count:2}},{{Slot:1b,id:"minecraft:coal",count:1}}'
        lines.append(f"setblock {x} {y} {z} {COOKERS[kind]}{{Items:[{held}]}}")
    done = 0
    for moment in sorted({n * t + d for t in times for n in (1, 2) for d in (-1, 0)} | {1}):
        lines.append(f"settle {moment - done}")
        done = moment
        lines += [f"contents {kind}/{name} {item}/{moment} {x} {y} {z}" for (x, y, z), (name, _, item) in zip(places, asked)]
    # The experience the player gets with the result, a fraction of it drawn.
    for name, r, item in asked:
        held = f'{{Slot:2b,id:"minecraft:{short(r["result"]["id"])}",count:1}}'
        for uses in (1, 7):
            block = f'{COOKERS[kind]}{{Items:[{held}],RecipesUsed:{{"minecraft:{name}":{uses}}}}}'
            lines.append(f"rolls {kind}/{name} {item}/experience{uses} 20 | setblock {HERE} {block} ; useon {HERE} ; click 2 0 1 ; close ; clear @a")
    return lines


def campfire() -> list[str]:
    lines = []
    for name, r in data().recipes("campfire_cooking").items():
        time = r["cookingtime"]
        for item, fire in itertools.product(data().items(r["ingredient"]), ("campfire", "soul_campfire")):
            lines.append(
                f"rolls campfire_cooking/{name} {item}/{fire} 1 | setblock {HERE} {fire} ; item replace entity @a hotbar.0 with {item} 2 ; "
                f"useon {HERE} ; read {HERE} ; settle 9 ; useon {HERE} ; settle {time - 10} ; read {HERE} ; settle 1 ; read {HERE} ; settle 9 ; read {HERE}"
            )
    return ["clear @a", *lines, "clear @a"]


def brewing() -> list[str]:
    """Each recipe in its own stand, with two bottles it takes and one of water."""
    asked = list(data().recipes("brewing").items())
    lines, places = [], box(len(asked))

    def bottle(slot: int, item: str, potion: str) -> str:
        return f'{{Slot:{slot}b,id:"minecraft:{item}",count:1,components:{{"minecraft:potion_contents":{{potion:"{potion}"}}}}}}'

    for (x, y, z), (_, r) in zip(places, asked):
        item, potion = short(r["input"]["item"]), r["input"]["potion_contents"]["potions"]
        reagent = data().items(r["reagent"]["item"])[0]
        held = [bottle(0, item, potion), bottle(1, "potion", "minecraft:water"), bottle(2, item, potion)]
        held += [f'{{Slot:3b,id:"minecraft:{reagent}",count:2}}', '{Slot:4b,id:"minecraft:blaze_powder",count:1}']
        lines.append(f"setblock {x} {y} {z} brewing_stand{{Items:[{','.join(held)}]}}")
    done = 0
    for moment in (1, 2, 399, 400, 401, 402):
        lines.append(f"settle {moment - done}")
        done = moment
        lines += [f"contents {name} {moment} {x} {y} {z}" for (x, y, z), (name, _) in zip(places, asked)]
    return lines


# ---- blocks with a menu of their own ----


def stonecutting() -> list[str]:
    counts = {}
    for r in data().recipes("stonecutting").values():
        for item in data().items(r["ingredient"]):
            counts[item] = counts.get(item, 0) + 1
    lines = []
    for item, count in sorted(counts.items()):
        lines += ["clear @a", f"useon {HERE}", f"put 0 {item} 3", f"show stonecutting/{item} put"]
        for i in range(count + 1):
            lines += [f"button {i}", f"show stonecutting/{item} button{i}"]
        lines += [f"button {count - 1}", "click 1 0 0", f"show stonecutting/{item} taken", "click 1 0 1", "close"]
    return lines


def smithing() -> list[str]:
    d, lines = data(), []

    def add(subject: str, case: str, *items: str):
        lines.extend(["clear @a", f"useon {HERE}", *(f"put {i} {item}" for i, item in enumerate(items) if item)])
        lines.extend([f"show {subject} {case}", "click 3 0 0", f"show {subject} {case}/taken", "close"])

    for name, r in d.recipes("smithing_transform").items():
        template, addition = d.items(r["template"])[0], d.items(r["addition"])
        for base in d.items(r["base"]):
            for material in addition:
                add(f"smithing/{name}", f"{base}/{material}", template, base, material)
            worn = f"{base}[damage=11,enchantments={{unbreaking:2}},{NAMED}]"
            add(f"smithing/{name}", f"{base}/worn", f"{template} 2", worn, f"{addition[0]} 2")
            add(f"smithing/{name}", f"{base}/less", None, base, addition[0])
    for name, r in d.recipes("smithing_trim").items():
        template, additions = d.items(r["template"])[0], d.items(r["addition"])
        for base in d.items(r["base"]):
            add(f"smithing/{name}", f"{base}/{additions[0]}", template, base, additions[0])
        for material in additions:
            add(f"smithing/{name}", f"material/{material}", template, "iron_chestplate", material)
        trim = f'trim={{pattern:"{r["pattern"]}",material:"iron"}}'
        add(f"smithing/{name}", "same", template, f"iron_chestplate[{trim}]", "iron_ingot")
        add(f"smithing/{name}", "again", template, f"iron_chestplate[{trim},damage=4]", "diamond")
    return lines


def loom() -> list[str]:
    d, lines = data(), []
    asked = [(None, i, name) for i, name in enumerate(d.tag("no_item_required", "banner_pattern"))]
    for tag in d.folder("tags/banner_pattern/pattern_item"):
        item = tag + "_banner_pattern"
        asked += [(item, i, name) for i, name in enumerate(d.tag(f"pattern_item/{tag}", "banner_pattern"))]
    banners = d.tag("banners")
    for rank, (item, i, name) in enumerate(asked):
        for shift in (0, 5, 11):
            banner, dye = banners[(rank + shift) % 16], DYES[(rank * 3 + shift) % 16]
            lines += ["clear @a", f"useon {HERE}", f"put 0 {banner} 2", f"put 1 {dye}_dye 2", *([f"put 2 {item}"] if item else [])]
            lines += [f"show loom/{name} {banner}/{dye}/put", f"button {i}", f"show loom/{name} {banner}/{dye}"]
            lines += ["click 3 0 0", f"show loom/{name} {banner}/{dye}/taken", "close"]
    for count in (5, 6):
        banner = f"white_banner[banner_patterns=[{','.join([LAYER] * count)}]]"
        lines += ["clear @a", f"useon {HERE}", f"put 0 {banner}", "put 1 red_dye", "button 3", f"show loom/layers {count}", "close"]
    lines += ["clear @a", f"useon {HERE}", "put 0 white_banner", "put 1 red_dye", "button 3", "put 1 blue_dye", "show loom/change dye"]
    lines += ["put 2 creeper_banner_pattern", "show loom/change item"]
    lines += [f"put 0 red_banner[banner_patterns=[{','.join([LAYER] * 6)}]]", "show loom/change full", "close"]
    return lines


def cartography() -> list[str]:
    lines = ["clear @a", "item replace entity @a hotbar.0 with map", "use main"]
    drawn, unknown = "filled_map[map_id=0]", "filled_map[map_id=99]"
    for case, items in {
        "scale": (drawn, "paper"),
        "lock": (drawn, "glass_pane"),
        "copy": (drawn, "map"),
        "copies": (f"{drawn} 3", "map 5"),
        "unknown-scale": (unknown, "paper"),
        "unknown-lock": (unknown, "glass_pane"),
        "unknown-copy": (unknown, "map"),
        "named": (f"filled_map[map_id=0,{NAMED}]", "map"),
        "other": (drawn, "stone"),
        "alone": (drawn,),
        "empty": ("map", "paper"),
    }.items():
        lines += ["clear @a", f"useon {HERE}", *(f"put {i} {item}" for i, item in enumerate(items))]
        lines += [f"show cartography {case}", "click 2 0 0", f"show cartography {case}/taken", "close"]
    # The whole pile in one quick move, then what each slot received, thrown: room for all, or for one map only.
    crafting = [f"put {i} paper 2" for i in (1, 2, 3, 4, 6, 7, 8, 9)]
    for case, result, last, puts in (
        ("scale", 2, 38, [f"put 0 {drawn} 2", "put 1 paper 2"]),
        ("lock", 2, 38, [f"put 0 {drawn} 2", "put 1 glass_pane 2"]),
        ("copy", 2, 38, [f"put 0 {drawn} 2", "put 1 map 2"]),
        ("crafted", 0, 45, [f"put 5 {drawn} 2", *crafting]),
    ):
        if case == "crafted":
            lines.append(f"setblock {HERE} crafting_table")
        for room, fill in (("room", []), ("full", [f"item replace entity @a container.{i} with stone 64" for i in range(36)])):
            steps = ["clear @a", *fill, f"useon {HERE}", *puts, "show", f"click {result} 0 1", "show", f"click {result} 0 0", "show"]
            steps += ["click -999 0 0", *(f"click {last - i} 1 4" for i in range(2)), "close"]
            lines.append(f"rolls cartography pile-{case}/{room} 1 | " + " ; ".join(steps))
    return lines


def pair(subject: str, case: str, one: str | None, two: str | None = None, name: str | None = None, before=(), draws: int = 1) -> str:
    """Two items on an anvil or a grindstone, the result taken: what is left, the level, the experience."""
    put = [f"put {i} {item}" for i, item in enumerate((one, two)) if item]
    named = [f"rename {name}"] if name is not None else []
    steps = ["clear @a", *before, f"useon {HERE}", *put, *named, "show", "click 2 0 0", "show", "close"]
    return f"rolls {subject} {case} {draws} | " + " ; ".join(steps)


def book(name: str, level: int) -> str:
    return f"enchanted_book[stored_enchantments={{{name}:{level}}}]"


def anvil() -> list[str]:
    d = data()
    lines = []

    def add(*words, **more):
        # A new anvil each time: it wears.
        lines.append(pair(*words, **more, before=[f"setblock {HERE} anvil", f"experience set @a {level} levels"]))

    level = 39
    tools = {}
    for name, e in d.folder("enchantment").items():
        tools[name] = d.items(e["supported_items"])
        top, first = e["max_level"], tools[name][0]
        for item in tools[name]:
            add(f"anvil/{name}", f"book/{item}", item, book(name, top))
        for a, b in itertools.product(range(1, top + 1), repeat=2):
            add(f"anvil/{name}", f"levels/{a}+{b}", f"{first}[enchantments={{{name}:{a}}}]", book(name, b))
            add(f"anvil/{name}", f"books/{a}+{b}", book(name, a), book(name, b))
        add(f"anvil/{name}", "wrong", "stick", book(name, 1))
        add(f"anvil/{name}", "above", f"{first}[enchantments={{{name}:{top + 2}}}]", book(name, 1))
    # Which ones refuse each other.
    for one, two in itertools.permutations(tools, 2):
        if common := [i for i in tools[one] if i in tools[two]]:
            add(f"anvil/{one}", f"with/{two}", f"{common[0]}[enchantments={{{one}:1}}]", book(two, 1))
    for item in wearing():
        add("anvil/same", item, f"{item}[damage=30]", f"{item}[damage=40]")
        add("anvil/same", f"{item}/enchanted", f"{item}[damage=30,enchantments={{unbreaking:1}}]", f"{item}[damage=9,enchantments={{unbreaking:1,mending:1}}]")
    for tag in d.folder("tags/item"):
        if not (tag.startswith("repairs_") or tag.endswith("_tool_materials")):
            continue
        kind = tag.removeprefix("repairs_").removesuffix("_tool_materials").removesuffix("_armor").removesuffix("_helmet")
        kind = {"gold": "golden", "chain": "chainmail"}.get(kind, kind)
        for item, material, count in itertools.product([i for i in wearing() if i.startswith(kind + "_")], d.tag(tag), (1, 3, 5)):
            add(f"anvil/material/{tag}", f"{item}/{material}/{count}", f"{item}[damage=50]", f"{material} {count}")
    others = (("elytra", "phantom_membrane"), ("mace", "breeze_rod"), ("shield", "oak_planks"), ("shield", "stone"), ("bow", "stick"))
    for (item, material), count in itertools.product(others, (1, 2, 4, 6)):
        add("anvil/material/others", f"{item}/{material}/{count}", f"{item}[damage=300]", f"{material} {count}")
    for cost in (0, 1, 3, 7, 15, 31, 38, 39, 63, 2147483647):
        add("anvil/work", f"left{cost}", f"diamond_sword[repair_cost={cost}]", book("sharpness", 1))
        add("anvil/work", f"right{cost}", "diamond_sword", f"enchanted_book[repair_cost={cost},stored_enchantments={{sharpness:1}}]")
        add("anvil/work", f"name{cost}", f"diamond_sword[repair_cost={cost}]", name="B")
    for case, item, name in (
        ("name", "stone 5", "B"),
        ("same-name", f"stone[{NAMED}]", "A"),
        ("no-name", f"stone[{NAMED}]", ""),
        ("own-name", "stone", "Stone"),
        ("fifty", "stone", "c" * 50),
        ("too-long", "stone", "c" * 51),
        ("nothing", None, "B"),
    ):
        add("anvil/name", case, item, name=name)
    add("anvil/name", "with-book", "diamond_sword", book("sharpness", 5), name="B")
    add("anvil/name", "stack", "stick 4", "stick 4", name="B")
    for level in (0, 1, 4, 5, 6):
        add("anvil/level", str(level), "diamond_sword", book("sharpness", 5))
    # How it wears, by the draws.
    found = {"anvil": "marker", "chipped_anvil": "armor_stand", "damaged_anvil": "pig"}
    for state in found:
        steps = [f"setblock {HERE} {state}", "experience set @a 9 levels", f"useon {HERE}", "put 0 stone", "rename B", "click 2 0 0", "show", "close"]
        steps += ["clear @a", *(f"execute if block {HERE} {block} run summon {kind}" for block, kind in found.items())]
        lines.append(f"rolls anvil/wear {state} 200 | " + " ; ".join(steps))
    return lines


def grindstone() -> list[str]:
    d, lines = data(), []
    for name, e in d.folder("enchantment").items():
        first = d.items(e["supported_items"])[0]
        for level in range(1, e["max_level"] + 1):
            carved = f"{first}[enchantments={{{name}:{level}}},repair_cost=7,{NAMED}]"
            lines.append(pair(f"grindstone/{name}", f"item{level}", carved, draws=10))
            lines.append(pair(f"grindstone/{name}", f"book{level}", None, book(name, level), draws=10))
    for item in wearing():
        lines.append(pair("grindstone/same", item, f"{item}[damage=30]", f"{item}[damage=40]"))
        carved = f"{item}[damage=30,enchantments={{unbreaking:3,vanishing_curse:1}}]"
        lines.append(pair("grindstone/same", f"{item}/enchanted", carved, f"{item}[damage=9,enchantments={{mending:1}}]"))
    cursed = "iron_sword[enchantments={vanishing_curse:1}]"
    for case, one, two in (
        ("plain", "iron_sword", None),
        ("other", "iron_sword[damage=5]", "iron_axe[damage=5]"),
        ("books", book("sharpness", 3), book("smite", 2)),
        ("cursed", cursed, None),
        ("two-curses", cursed, cursed),
        ("with-book", book("sharpness", 1), "book"),
        ("not-worn", "iron_sword", "iron_sword"),
        ("larger", "iron_sword[damage=5,max_damage=900]", "iron_sword[damage=5]"),
        ("unbreakable", "iron_sword[damage=5,unbreakable={}]", "iron_sword[damage=5]"),
        ("stone", "stone", None),
        ("carved", "stone[enchantments={sharpness:2}] 3", None),
        ("two-carved", "stone[enchantments={sharpness:2}]", "stone[enchantments={sharpness:2}]"),
    ):
        lines.append(pair("grindstone/cases", case, one, two))
    return lines


def enchanting() -> list[str]:
    """The three offers of a table and what each gives, 0 to 15 bookshelves: 30 seeds for a few items, and in
    turn for every other."""
    d = data()
    items = {"book", *(i for tag in d.folder("tags/item/enchantable") for i in d.tag(f"enchantable/{tag}"))}
    lines = ["fill -2 -60 0 2 -59 4 air", f"setblock {HERE} enchanting_table"]
    shelves = [(x, y, z) for y in (-60, -59) for z in range(5) for x in (-2, 2)][:15]
    taken = f"clear @a ; experience set @a 50 levels ; xpseed %n ; useon {HERE} ; "
    for count in range(16):
        if count:
            lines.append("setblock {} {} {} bookshelf".format(*shelves[count - 1]))
        for rank, item in enumerate(sorted(items)):
            seeds = 30 if item in ("diamond_sword", "golden_helmet", "book", "bow") or rank % 16 == count else 2
            for row in range(3):
                steps = f"put 0 {item} ; put 1 lapis_lazuli 9 ; show ; button {row} ; show ; close"
                lines.append(f"rolls enchanting/{item} shelves{count}/row{row} {seeds} | {taken}{steps}")
    for case, steps in {
        "no-lapis": "put 0 diamond_sword ; show ; button 0 ; show",
        "little-lapis": "put 0 diamond_sword ; put 1 lapis_lazuli 2 ; button 2 ; show ; button 1 ; show",
        "low-level": "experience set @a 2 levels ; put 0 diamond_sword ; put 1 lapis_lazuli 3 ; button 2 ; show ; button 0 ; show",
        "enchanted": "put 0 diamond_sword[enchantments={sharpness:1}] ; show",
        "stone": "put 0 stone ; show",
        "stack": "put 0 book 5 ; put 1 lapis_lazuli 9 ; show ; button 0 ; show",
        "wrong-button": "put 0 book ; put 1 lapis_lazuli 9 ; button 3 ; show",
        "next-seed": "put 0 book ; put 1 lapis_lazuli 9 ; button 0 ; put 0 book ; show",
    }.items():
        lines.append(f"rolls enchanting/cases {case} 10 | {taken}{steps} ; close")
    return lines


# ---- loot ----

# What the player holds to break a block, and how many draws.
TOOLS = {
    "hand": ("air", 200),
    "pickaxe": ("netherite_pickaxe[unbreakable={}]", 200),
    "fortune": ("netherite_pickaxe[unbreakable={},enchantments={fortune:3}]", 200),
    "silk": ("netherite_pickaxe[unbreakable={},enchantments={silk_touch:1}]", 10),
    "shears": ("shears[unbreakable={}]", 40),
    "sword": ("netherite_sword[unbreakable={}]", 10),
    "shovel": ("netherite_shovel[unbreakable={},enchantments={fortune:1}]", 40),
    "axe": ("netherite_axe[unbreakable={}]", 10),
    "hoe": ("netherite_hoe[unbreakable={},enchantments={fortune:2}]", 40),
}


def tables(folder: str) -> list[str]:
    return list(data().folder(f"loot_table/{folder}"))


def blocks(*tools: str) -> list[str]:
    """Every block broken by the player with each tool, in its first state."""
    lines = []
    for tool in tools:
        item, count = TOOLS[tool]
        lines.append(f"item replace entity @a hotbar.0 with {item}")
        for i, block in enumerate(tables("blocks")):
            lines.append(f"rolls loot/blocks/{block} {tool} {count} | setblock {HERE} {block} strict ; break {HERE}")
            lines.append(f"setblock {HERE} air strict")
            if i % 20 == 0:
                lines.append("settle 1")
    return [*lines, "clear @a"]


def states(part: str, parts: str) -> list[str]:
    """Every state of every block, broken with a few tools."""
    size = 36000 // int(parts)
    first, lines = int(part) * size, []
    for x in range(first, first + size, 500):
        for tool, seeds in (("hand", 2), ("fortune", 2), ("silk", 1), ("shears", 1)):
            lines += [f"item replace entity @a hotbar.0 with {TOOLS[tool][0]}", f"states state/{tool} {seeds} {x} {x + 499} | setblock {HERE} %s strict ; break {HERE}"]
            lines += [f"setblock {HERE} air strict", "settle 1"]
    return [*lines, "clear @a"]


def blown() -> list[str]:
    """Every block next to an explosion: what survives it."""
    return [
        f"rolls loot/blocks/{block} blown 20 | setblock 0 -50 2 {block} strict ; summon tnt 1.5 -50 2.5 {{fuse:1}} ; settle 1 ; setblock 0 -50 2 air strict"
        for block in tables("blocks")
    ]


STRUCK = "damage @e[tag=t,limit=1] 100000 "
# What is held, how many draws, who else is there, and the blow.
WAYS = {
    "player": ("air", 200, [], "player_attack by @p"),
    "looting": ("netherite_sword[enchantments={looting:3}]", 200, [], "player_attack by @p"),
    "alone": ("air", 40, [], "generic"),
    "burning": ("air", 40, [], "player_attack by @p"),
    "skeleton": (
        "air",
        40,
        ["summon skeleton 4.5 -60 2.5 {Tags:[s],NoAI:1b}", "summon arrow 4.5 -50 2.5 {Tags:[a]}"],
        "arrow by @e[tag=a,limit=1] from @e[tag=s,limit=1]",
    ),
    "frog": ("air", 40, ["summon frog 4.5 -60 2.5 {Tags:[s],NoAI:1b}"], "mob_attack by @e[tag=s,limit=1]"),
}


def entities(*ways: str) -> list[str]:
    """Every creature killed in each way. `natural`: as a command brings it, with what it may wear."""
    lines = []
    for way in ways:
        if way == "charged":
            lines += charged()
            continue
        held, count, others, blow = WAYS.get(way) or WAYS["player"]
        lines.append(f"item replace entity @a hotbar.0 with {held}")
        kinds = [(table, table, "") for table in tables("entities") if table != "player"]
        kinds = [(t, "sheep", f",Color:{DYES.index(k.split('/')[1])}b") if "/" in k else (t, k, x) for t, k, x in kinds]
        kinds += [(k, k, f",Size:{size}") for k in ("slime", "magma_cube", "sulfur_cube") for size in (0, 1, 3)]
        if way == "frog":
            for kind in ("cold", "temperate", "warm"):
                frog = f"summon frog 4.5 -60 2.5 {{Tags:[s],NoAI:1b,variant:\"minecraft:{kind}\"}}"
                lines.append(f"rolls loot/entities/magma_cube frog/{kind} {count} | summon magma_cube 2.5 -60 2.5 {{Tags:[t]}} ; {frog} ; {STRUCK}{blow}")
                lines.append("settle 1")
        for table, kind, fields in kinds:
            if way == "natural":
                steps = [f"summon {kind} 2.5 -60 2.5", f"damage @e[type={kind},limit=1] 100000 {blow}"]
            else:
                fire = ",Fire:200s" * (way == "burning")
                steps = [f"summon {kind} 2.5 -60 2.5 {{Tags:[t]{fields}{fire}}}", *others, STRUCK + blow]
            case = way + fields.lower().replace(":", "").replace(",", "/")
            lines += [f"rolls loot/entities/{table} {case} {count} | " + " ; ".join(steps), "settle 1"]
    return [*lines, "clear @a"]


def charged() -> list[str]:
    """Every creature next to a charged creeper which explodes: its head."""
    lines = ["clear @a", "gamemode creative @a", "gamerule mob_griefing false"]
    for table in tables("entities"):
        if table != "player" and "/" not in table:
            victim = f"summon {table} 2.5 -60 6.5 {{Tags:[t],Health:1f,NoAI:1b}}"
            creeper = "summon creeper 4.5 -60 6.5 {powered:1b,ignited:1b,Fuse:1s}"
            lines += [f"rolls loot/entities/{table} charged 40 | {victim} ; {creeper} ; settle 3", "settle 1"]
    return [*lines, "gamerule mob_griefing true", "gamemode survival @a"]


def scattered() -> list[str]:
    """What a block holds, thrown when it breaks: empty, with a few things, full; and what is drawn meanwhile."""
    lines = []
    sizes = {"chest": 27, "trapped_chest": 27, "barrel": 27, "dispenser": 9, "dropper": 9, "crafter": 9, "hopper": 5, "furnace": 3}
    sizes |= {"blast_furnace": 3, "smoker": 3, "brewing_stand": 5, "chiseled_bookshelf": 6, "oak_shelf": 3, "campfire": 4, "shulker_box": 27}
    for block, size in sizes.items():
        for case, slots in {"empty": [], "few": [1, size - 1], "full": range(size)}.items():
            held = ",".join(f'{{Slot:{slot}b,id:"minecraft:dirt",count:{1 if size in (3, 4, 6) else 64 - slot}}}' for slot in slots)
            block_state = f"{block}[slot_0_occupied=true]" if block == "chiseled_bookshelf" and slots else block
            for way, broken in {"broken": f"break {HERE}", "destroyed": f"setblock {HERE} air destroy"}.items():
                lines.append(f"rolls scattered/{block} {case}/{way} 20 | setblock {HERE} {block_state}{{Items:[{held}]}} strict ; {broken} ; drawn")
    # The experience a furnace keeps, each recipe drawing its own fraction: two worth the same, as nothing sets their order.
    held = 'Items:[{Slot:2b,id:"minecraft:cooked_beef",count:1}]'
    for case, recipes in {"one": ("cooked_beef",), "two": ("cooked_beef", "cooked_porkchop")}.items():
        used = ",".join(f'"minecraft:{name}":10' for name in recipes)
        block = f"furnace{{{held},RecipesUsed:{{{used}}}}}"
        for way, ended in {"broken": f"break {HERE}", "destroyed": f"setblock {HERE} air destroy", "taken": f"useon {HERE} ; click 2 0 1 ; close ; clear @a"}.items():
            lines.append(f"rolls scattered/furnace {case}-cooked/{way} 20 | setblock {HERE} {block} strict ; {ended} ; drawn")
    pot = '{item:{id:"minecraft:dirt",count:64}}'
    for block, held in (("decorated_pot", ""), ("decorated_pot", pot), ("jukebox", ""), ("lectern", ""), ("beehive", ""), ("spawner", ""), ("creaking_heart[natural=true]", "")):
        lines.append(f"rolls scattered/{block.split('[')[0]} {'held' if held else 'empty'} 20 | setblock {HERE} {block}{held} strict ; break {HERE} ; drawn")
    for cart in ("chest_minecart", "hopper_minecart", "oak_chest_boat"):
        for case, held in (("empty", ""), ("few", 'Items:[{Slot:2b,id:"minecraft:dirt",count:64}]')):
            lines.append(f"rolls scattered/{cart} {case} 20 | summon {cart} 2.5 -60 2.5 {{Tags:[t],{held}}} ; damage @e[tag=t,limit=1] 1000 player_attack by @p ; drawn")
    # What hangs on it falls when it goes, before its own loot.
    lines.append(f"rolls scattered/hung torches 20 | setblock {HERE} stone strict ; setblock 0 -59 2 torch strict ; setblock 1 -60 2 wall_torch[facing=east] strict ; break {HERE} ; drawn")
    lines.append(f"rolls scattered/hung plants 20 | setblock {HERE} dirt strict ; setblock 0 -59 2 tall_grass[half=lower] strict ; setblock 0 -58 2 tall_grass[half=upper] strict ; break {HERE} ; drawn")
    lines.append(f"rolls scattered/hung door 20 | setblock {HERE} oak_door[half=lower] strict ; setblock 0 -59 2 oak_door[half=upper] strict ; break {HERE} ; drawn")
    lines.append(f"rolls scattered/hung chests 20 | setblock {HERE} chest[type=left,facing=north] strict ; setblock 1 -60 2 chest[type=right,facing=north] strict ; break {HERE} ; drawn ; setblock 1 -60 2 air strict")
    for tool in ("stone_shovel[enchantments={unbreaking:3}]", "shears[enchantments={unbreaking:3}]"):
        lines.append(f"item replace entity @a hotbar.0 with {tool}")
        for block in ("dirt", "gravel", "tall_grass", "sunflower", "large_fern"):
            upper = f" ; setblock 0 -59 2 {block}[half=upper] strict" if block in ("tall_grass", "sunflower", "large_fern") else ""
            lines.append(f"rolls scattered/tool {block}/{tool.split('[')[0]} 20 | setblock {HERE} {block} strict{upper} ; break {HERE} ; show ; drawn")
    return [*lines, "clear @a"]


def placed_by_hand() -> list[str]:
    """What a block takes from the item the player places, and what it gives once broken: the pots whole,
    the others with a name, a lock, contents or what is theirs."""
    name, lock = 'custom_name="A"', 'lock={items:"minecraft:stick"}'
    sealed = 'container_loot={loot_table:"minecraft:chests/igloo_chest",seed:5L}'
    held = "container=[{slot:1,item:{id:\"minecraft:dirt\",count:3}}]"
    sides = ["back", "left", "right", "front"]
    sherds = ["brick", "angler_pottery_sherd", "brick", "blade_pottery_sherd"]
    faces = ",".join(f'{side}:"minecraft:{sherd}"' for side, sherd in zip(sides, sherds, strict=True))
    cases = {
        "decorated_pot": ["", "pot_decorations={}", "!pot_decorations", 'pot_decorations={front:"minecraft:angler_pottery_sherd"}', f"pot_decorations={{{faces}}}"]
        + ["container=[{slot:0,item:{id:\"minecraft:dirt\",count:3}}]", name],
        "white_banner": ["", name, 'banner_patterns=[{pattern:"minecraft:creeper",color:"red"}]'],
        "beehive": ["", 'bees=[{entity_data:{id:"minecraft:bee"},ticks_in_hive:0,min_ticks_in_hive:2400}]', "block_state={honey_level:\"5\"}"],
        "skeleton_skull": ["", name, 'note_block_sound="minecraft:entity.cow.ambient"'],
        "oak_sign": ["", name, "waxed={}"],
        "campfire": ["", held],
        "oak_shelf": ["", held],
        "chiseled_bookshelf": ["", 'container=[{slot:1,item:{id:"minecraft:book"}}]'],
        "enchanting_table": ["", name],
        "beacon": ["", name, lock],
    }
    for block in ("chest", "copper_chest", "barrel", "shulker_box", "hopper", "dispenser", "dropper", "crafter"):
        cases[block] = ["", name, lock, held, sealed]
    for block in ("furnace", "blast_furnace", "smoker", "brewing_stand"):
        cases[block] = ["", name, lock, held]
    # These write from the start fields which we only write once they serve: their data are not read.
    bare = {"beehive", "campfire", "oak_shelf", "chiseled_bookshelf", "beacon", "chest", "copper_chest", "barrel"}
    bare |= {"hopper", "dispenser", "dropper", "crafter"}
    lines = []
    for block, stacks in cases.items():
        read = "" if block in bare else f"read {HERE}"
        for i, components in enumerate(stacks):
            case = components.lstrip("!").split("=")[0] or "plain"
            for tool in ("hand", "pickaxe", "silk"):
                steps = [f"setblock {HERE} air strict", f"item replace entity @a hotbar.0 with {block}[{components}]", "useon 0 -61 2", *filter(None, [read])]
                steps += [f"item replace entity @a hotbar.0 with {TOOLS[tool][0]}", f"break {HERE}", "drawn"]
                lines.append(f"rolls placed/{block} {i}/{case}/{tool} 10 | " + " ; ".join(steps))
        lines.append("settle 1")
    return [*lines, f"setblock {HERE} air strict", "clear @a"]


def containers() -> list[str]:
    """The tables which fill a chest, in a chest the player opens; the others of the kind in what holds them."""
    lines = []
    for table, content in data().folder("loot_table").items():
        if short(content.get("type", "")) != "chest":
            continue
        held = f'{{LootTable:"minecraft:{table}",LootTableSeed:%nL}}'
        opened = f"useon {HERE} ; close ; read {HERE}"
        lines.append(f"rolls loot/{table} opened 200 | setblock {HERE} chest{held} strict ; {opened}")
        holder = {"barrels": "barrel", "dispensers": "dispenser", "pots": "decorated_pot"}.get(table.split("/")[0])
        if holder == "decorated_pot":
            lines.append(f"rolls loot/{table} {holder} 40 | setblock {HERE} {holder}{held} strict ; break {HERE}")
        elif holder:
            lines.append(f"rolls loot/{table} {holder} 40 | setblock {HERE} {holder}{held} strict ; {opened} ; break {HERE}")
        lines.append(f"rolls loot/{table} broken 20 | setblock {HERE} chest{held} strict ; break {HERE}")
        # Without a seed of its own: the sequence of the table.
        lines.append(f'rolls loot/{table} sequence 20 | setblock {HERE} chest{{LootTable:"minecraft:{table}"}} strict ; {opened}')
        lines.append("settle 1")
    return lines


def others() -> list[str]:
    """The tables no block, creature or chest draws: by the command, as the player."""
    into = f"loot replace block {HERE} container.0 27"
    lines = [f"setblock {HERE} chest strict"]
    for table, content in data().folder("loot_table").items():
        kind = short(content.get("type", ""))
        if kind in ("block", "chest") or table.startswith("entities/"):
            continue
        way = f"fish minecraft:{table} 0 -60 0 mainhand" if kind == "fishing" else f"loot minecraft:{table}"
        lines.append(f"rolls loot/{table} command 200 | execute as @p run {into} {way} ; read {HERE}")
    for luck in (1, 3):
        rod = f"fishing_rod[enchantments={{luck_of_the_sea:{luck}}}]"
        lines.append(f"rolls loot/gameplay/fishing luck{luck} 200 | {into} fish minecraft:gameplay/fishing 0 -60 0 {rod} ; read {HERE}")
    return lines


def used() -> list[str]:
    """What a tool takes from a block or a creature which stays."""
    lines = ["item replace entity @a hotbar.0 with shears[unbreakable={}]"]
    shorn = {f"sheep/{color}": f"sheep 1.5 -60 1.5 {{Color:{i}b}}" for i, color in enumerate(DYES)}
    shorn |= {f"mooshroom/{kind}": f'mooshroom 1.5 -60 1.5 {{Type:"{kind}"}}' for kind in ("red", "brown")}
    shorn |= {"bogged": "bogged 1.5 -60 1.5 {NoAI:1b}", "snow_golem": "snow_golem 1.5 -60 1.5 {NoAI:1b}"}
    for table, kind in shorn.items():
        lines += [f"rolls loot/shearing/{table} used 200 | summon {kind} ; interact 1", "settle 1"]
    for block, table in (("pumpkin", "carve/pumpkin"), ("beehive[honey_level=5]", "harvest/beehive"), ("bee_nest[honey_level=5]", "harvest/beehive")):
        lines.append(f"rolls loot/{table} {block.split('[')[0]} 200 | setblock {HERE} {block} strict ; useon {HERE}")
    lines.append("item replace entity @a hotbar.0 with netherite_hoe[unbreakable={}]")
    lines.append(f"rolls loot/till/rooted_dirt used 200 | setblock {HERE} rooted_dirt strict ; useon {HERE}")
    lines.append("item replace entity @a hotbar.0 with brush[unbreakable={}]")
    lines.append("rolls loot/brush/armadillo used 200 | summon armadillo 1.5 -60 1.5 {NoAI:1b} ; interact 1")
    lines.append("item replace entity @a hotbar.0 with air")
    for block in ("sweet_berry_bush[age=2]", "sweet_berry_bush[age=3]", "cave_vines[berries=true]", "cave_vines_plant[berries=true]"):
        table = "sweet_berry_bush" if "sweet" in block else "cave_vine"
        lines.append(f"rolls loot/harvest/{table} {block.replace('[', '/').rstrip(']')} 200 | setblock {HERE} {block} strict ; useon {HERE}")
    return [*lines, "clear @a"]


def fishing() -> list[str]:
    """A rod cast and reeled in at the bite: how long it waits, what comes, the experience, the wear."""
    lines = ["fill -5 -63 3 5 -61 13 water", "tp @a 0.5 -60 0.5 0 20"]

    def add(case: str, draws: int, rod: str = "", *before: str, wait: int = 1200, bob: str = "") -> None:
        steps = ["clear @a", f"item replace entity @a hotbar.0 with fishing_rod{rod}", *before]
        steps += ["use main", *([f"bob {bob}"] if bob else []), f"bite {wait}", "use main", "show", "drawn"]
        lines.extend([f"rolls fishing {case} {draws} | " + " ; ".join(steps), "kill @e[type=!player]", "settle 1"])

    add("cast", 10)
    lake, pool = "0.5 -61.2 8.5", "0.5 -61.2 4.5"
    add("plain", 60, bob=lake)
    for level in (1, 2, 3):
        add(f"lure{level}", 30, f"[enchantments={{lure:{level}}}]", bob=lake)
        add(f"luck{level}", 60, f"[enchantments={{luck_of_the_sea:{level},lure:3}}]", bob=lake)
    add("unbreaking", 20, "[enchantments={unbreaking:3,lure:3}]", bob=lake)
    add("last-use", 5, "[enchantments={lure:3},damage=63]", bob=lake)
    add("early", 5, wait=40)
    add("mob", 10, "", "summon cow 0.5 -60 4.5 {NoAI:1b,NoGravity:1b}", wait=40)
    add("item", 10, "", "summon item 0.5 -60 4.5 {Item:{id:\"minecraft:stone\",count:1},NoGravity:1b,PickupDelay:100s}", wait=40)
    lines.append("weather rain")
    add("rain", 20, bob=lake)
    lines.append("weather clear")
    lines.append("fill -6 -56 1 6 -56 14 stone")
    add("roof", 20, bob=lake)
    lines += ["fill -6 -56 1 6 -56 14 air", "fill -5 -63 3 5 -61 13 stone", "fill -1 -61 3 1 -61 6 water"]
    add("pond", 60, "[enchantments={luck_of_the_sea:3,lure:3}]", bob=pool)
    lines.append("fill -5 -61 3 5 -61 13 stone")
    add("ground", 5, wait=40)
    return [*lines, "clear @a"]


EVERY = {
    "shaped": shaped,
    "shapeless": shapeless,
    "special": special,
    "crafter": crafter,
    "cooking": cooking,
    "campfire": campfire,
    "brewing": brewing,
    "stonecutting": stonecutting,
    "smithing": smithing,
    "loom": loom,
    "cartography": cartography,
    "anvil": anvil,
    "grindstone": grindstone,
    "enchanting": enchanting,
    "blocks": blocks,
    "states": states,
    "blown": blown,
    "entities": entities,
    "containers": containers,
    "others": others,
    "scattered": scattered,
    "placed": placed_by_hand,
    "used": used,
    "fishing": fishing,
}


if __name__ == "__main__":
    sys.stdout.reconfigure(encoding="utf-8", newline="\n")
    print(expanded(Path(sys.argv[1]).read_text(encoding="utf-8")), end="")
