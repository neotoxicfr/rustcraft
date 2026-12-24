"""Readings of the single waits of a launch, for `scenes.py`: what the longest frame and the longest
server tick of the window were made of (`RUSTCRAFT_PERFLOG_STAGES=1`), the longest frame around a
save, the phases of the longest save (`RUSTCRAFT_SAVE_TIMINGS=1`), the longest frame after the last
click of the title screen and the time from that click to the world it opens, how long the large
packets of a server waited for the shared pool. Medians and percentiles hide those: each one happens
once.
"""
import re

# Lines of the client and of its integrated server (`frame_stages.rs`, `tick_stages.rs`, `save.rs`,
# `perf_log.rs`, `flow.rs`, `dims.rs`, `netstats.rs` of rc-client); the bench parses them, so they change together.
DATED = re.compile(r"\[\s*([\d.]+) s\]")
SLOWEST_FRAME = re.compile(r"\[perf\] \[\s*([\d.]+) s\] slowest frame ([\d.]+) ms = (.*), client relight ([\d.]+)")
SLOWEST_TICK = re.compile(r"\[perf\] \[\s*([\d.]+) s\] server slowest tick \d+ \([^)]*\): ([\d.]+) ms = (.*?), light ([\d.]+)")
SAVE = re.compile(r"singleplayer: save: \d+ chunks, snapshot ([\d.]+) ms")
SAVE_PHASES = re.compile(r"singleplayer: save snapshot ms: (.*?) \(chunks of every dimension: prepare ([\d.]+), encode ([\d.]+)\)")
TITLE_STEP = re.compile(r"demo outside a world at (\d+) ms: (\S+)")
CLICK = re.compile(r"(dc:)?-?[\d.]+:-?[\d.]+")
WORLD_ENTERED = re.compile(r"\[perf\] world entered at (\d+) ms")
IN_GAME = re.compile(r"\[perf\] in game at (\d+) ms")
POOL_WAIT = re.compile(r"network: (\d+) large packets read on the pool, waited ([\d.]+) ms on average and ([\d.]+) ms at most, "
                       r"read in ([\d.]+) ms on average")
DIMENSION_CHANGE = re.compile(r"singleplayer: minecraft:\S+ → minecraft:\S+ at ")

# Columns these readings add under a changing name (stages and phases), printed by the table of
# `scenes.py` as they come.
PREFIXES = ("worst frame:", "worst tick:", "worst save:")
AFTER_SAVE_S, AFTER_CLICK_S = 1.0, 2.0


def parts_of(text, separator):
    """`a 1.000 + b c 2.500` -> {"a": 1.0, "b c": 2.5}."""
    out = {}
    for part in text.split(separator):
        name, _, value = part.strip().rpartition(" ")
        if name:
            out[name] = float(value)
    return out


def worst(lines, rx, win, label, apart):
    """Composition of the longest one of the window: `label total ms`, one entry per stage, and
    `apart` (a time already inside the stages, never to be added to them)."""
    found = [x for x in (rx.search(l) for l in lines) if x and win(float(x.group(1)))]
    if not found:
        return {}
    x = max(found, key=lambda x: float(x.group(2)))
    return {f"{label}total ms": float(x.group(2)), f"{label}({apart}) ms": float(x.group(4)),
            **{f"{label}{name} ms": ms for name, ms in parts_of(x.group(3), " + ").items()}}


def save_phases(lines):
    """Phases of the save whose snapshot took longest, chunks of every dimension apart."""
    saves = []
    for x in (SAVE_PHASES.search(l) for l in lines):
        if x:
            phases = parts_of(x.group(1), ", ")
            saves.append((sum(phases.values()), phases, float(x.group(2)), float(x.group(3))))
    if not saves:
        return {}
    _, phases, prepare, encode = max(saves, key=lambda s: s[0])
    return {**{f"worst save:{name} ms": ms for name, ms in phases.items()},
            "worst save:(chunk prepare) ms": prepare, "worst save:(chunk encode) ms": encode}


def save_ranges(lines):
    """Seconds during which each save may have touched a frame: from the dated line before it
    (the save's own line carries no date) to `AFTER_SAVE_S` after the next dated one."""
    out, before, pending = [], None, 0
    for line in lines:
        if SAVE.search(line):
            pending += before is not None
        elif d := DATED.search(line):
            after = float(d.group(1))
            out += [(before, after + AFTER_SAVE_S)] * pending
            before, pending = after, 0
    return out + ([(before, before + AFTER_SAVE_S)] * pending if pending else [])


def longest_in(frames, ranges):
    """Longest of `frames` ((date in s, interval in ms)) with a part inside one of `ranges`, or NaN.
    A frame is dated at its end: a freeze longer than the range ends after it."""
    ms = [v for t, v in frames if any(a <= t and t - v / 1e3 <= b for a, b in ranges)]
    return max(ms) if ms else float("nan")


def after_last_click(lines, frames):
    """Longest frame of the seconds after the last click of the title screen: what it froze."""
    clicks = [float(x.group(1)) / 1e3 for x in (TITLE_STEP.search(l) for l in lines) if x and CLICK.fullmatch(x.group(2))]
    return {"frame_max_after_click_ms": longest_in(frames, [(t, t + AFTER_CLICK_S) for t in clicks[-1:]])}


def click_to_world(lines):
    """From the last click of the title screen before the first world to that world on screen,
    then to the player placed in it (its own chunks received). NaN without such a click."""
    nan, click, m = float("nan"), None, {}
    for line in lines:
        if x := TITLE_STEP.search(line):
            if "click_to_world_ms" not in m and CLICK.fullmatch(x.group(2)):
                click = float(x.group(1))
        elif click is None:
            continue
        elif (x := WORLD_ENTERED.search(line)) and "click_to_world_ms" not in m:
            m["click_to_world_ms"] = float(x.group(1)) - click
        elif (x := IN_GAME.search(line)) and "click_to_game_ms" not in m:
            m["click_to_game_ms"] = float(x.group(1)) - click
    return {"click_to_world_ms": nan, "click_to_game_ms": nan, **m}


def dimension_changes(lines):
    """Changes of dimension of the whole launch (their line carries no date)."""
    return {"dimension_changes": sum(DIMENSION_CHANGE.match(l) is not None for l in lines)}


def pool_wait(lines):
    """Large packets of the connection read on the shared pool (written when it ends: the client
    closes it before it exits)."""
    x = next((x for x in (POOL_WAIT.search(l) for l in lines) if x), None)
    return {k: float(x.group(i)) for i, k in enumerate(("pool_packets", "pool_wait_ms", "pool_wait_max_ms", "pool_read_ms"), 1)} if x else {}


def metrics(lines, frames, win):
    """All the readings above for one launch. `frames`: (date in s, interval in ms) of every frame."""
    in_window = [(t, ms) for t, ms in frames if win(t)]
    return {**worst(lines, SLOWEST_FRAME, win, "worst frame:", "client relight"),
            **worst(lines, SLOWEST_TICK, win, "worst tick:", "light"),
            **save_phases(lines), "frame_max_after_save_ms": longest_in(in_window, save_ranges(lines)),
            **after_last_click(lines, frames), **click_to_world(lines), **pool_wait(lines),
            **dimension_changes(lines)}
