"""What `run.py` says of the scenes compared: the verdict on each, the table, `report.json` and `report.md`."""

import datetime
import json
import tomllib
from dataclasses import dataclass, field
from pathlib import Path

from diff_state import Comparison, Difference

IDENTICAL, DIFFERENT, NOT_COMPARABLE = STATUSES = ("identical", "different", "not comparable")
ENTRY = {"scene": str, "fields": list, "reason": str, "date": datetime.date}


@dataclass
class Result:
    domain: str
    scene: str
    status: str
    # Why it is not comparable, or the first difference which is not a choice.
    says: str
    # Nothing to look at: identical, or different by choice only.
    expected: bool
    differences: dict[str, Difference] = field(default_factory=dict)
    not_held: list[str] = field(default_factory=list)
    events: int = 0
    subjects: int = 0

    @property
    def name(self) -> str:
        return f"{self.domain}/{self.scene}"


@dataclass
class Fault:
    """A fault put in a scene on our side only, to prove that the comparison of its domain sees faults."""

    domain: str
    scene: str
    change: str
    seen: bool
    says: str


class Known:
    """The differences of `known.toml`."""

    def __init__(self, path: Path, scenes: set[str]):
        self.entries = tomllib.loads(path.read_text(encoding="utf-8")).get("known", [])
        self.served = set()
        for entry in self.entries:
            if entry.keys() != ENTRY.keys() or not all(isinstance(entry[key], kind) for key, kind in ENTRY.items()):
                raise SystemExit(f"{path}: {entry}: expected {', '.join(ENTRY)}")
            if entry["scene"] not in scenes:
                raise SystemExit(f"{path}: no scene {entry['scene']}")

    def reasons(self, scene: str, differences) -> dict[str, str]:
        """The reason of each difference of the scene which is a choice, by field."""
        found = {}
        for i, entry in enumerate(self.entries):
            for name in entry["fields"] if entry["scene"] == scene else []:
                if name in differences:
                    self.served.add((i, name))
                    found[name] = entry["reason"]
        return found

    def useless(self, compared: set[str]) -> list[str]:
        """What no longer covers anything, among the scenes compared."""
        return [
            f"{entry['scene']}: {name}"
            for i, entry in enumerate(self.entries)
            for name in entry["fields"]
            if entry["scene"] in compared and (i, name) not in self.served
        ]


def describe(name: str, d: Difference) -> str:
    return f"tick {d.tick}, {name} ({d.where}): {d.reference} / {d.ours}"


def judge(domain: str, scene: str, comparison: Comparison, known: Known) -> Result:
    found = comparison.differences
    details = {"differences": found, "not_held": comparison.not_held, "events": comparison.events, "subjects": comparison.subjects}
    if not comparison.events:
        return Result(domain, scene, NOT_COMPARABLE, "nothing happens in it", False, **details)
    reasons = known.reasons(f"{domain}/{scene}", found)
    for name, difference in found.items():
        if name not in reasons:
            return Result(domain, scene, DIFFERENT, describe(name, difference), False, **details)
    if found:
        return Result(domain, scene, NOT_COMPARABLE, "choice: " + "; ".join(dict.fromkeys(reasons.values())), True, **details)
    return Result(domain, scene, IDENTICAL, "", True, **details)


def table(rows: list[list[str]]) -> list[str]:
    """Columns as wide as they need; the last one as it is."""
    widths = [max(len(row[i]) for row in rows) for i in range(len(rows[0]))]
    return ["  ".join(cell.ljust(width) for cell, width in zip(row, widths)).rstrip() for row in rows]


def scene_rows(results: list[Result]) -> list[list[str]]:
    # What a side does not hold is not part of "identical": said on the line itself.
    held = [f", {len(r.not_held)} fields not compared" if r.not_held else "" for r in results]
    told = [f" on {r.subjects} subjects, {len(r.differences)} differ" if r.subjects else "" for r in results]
    return [[r.name, r.status, f"{r.events} events{more}{less}", r.says] for r, more, less in zip(results, told, held)]


def domain_rows(results: list[Result], faults: list[Fault]) -> list[list[str]]:
    rows = [["domain", "scenes", *STATUSES, "fault seen", "first difference"]]
    seen = {fault.domain: "yes" if fault.seen else "NO" for fault in faults}
    for domain in dict.fromkeys(r.domain for r in results):
        own = [r for r in results if r.domain == domain]
        first = next((f"{r.scene}, {r.says}" for r in own if not r.expected), "-")
        counts = [str(sum(r.status == status for r in own)) for status in STATUSES]
        rows.append([domain, str(len(own)), *counts, seen.get(domain, "not played"), first])
    return rows


def failures(results: list[Result], faults: list[Fault], useless: list[str]) -> list[str]:
    """What makes the run fail."""
    return [
        *(f"{r.name}: {r.status}; again: {replay(r.name)}" for r in results if not r.expected),
        *(f"{f.domain}: a fault is not seen ({f.scene}, {f.change}): {f.says}" for f in faults if not f.seen),
        *(f"known.toml: no longer serves: {entry}" for entry in useless),
    ]


def replay(scene: str) -> str:
    return f"python -I tools/compare/run.py --scene {scene}"


def write(folder: Path, about: dict, results: list[Result], faults: list[Fault], failed: list[str]) -> None:
    """`report.json`, everything; `report.md`, to be read."""
    scenes = [{**vars(r), "differences": {name: vars(d) for name, d in r.differences.items()}, "replay": replay(r.name)} for r in results]
    whole = {**about, "scenes": scenes, "faults": [vars(f) for f in faults], "failures": failed}
    (folder / "report.json").write_text(json.dumps(whole, indent=1), encoding="utf-8")
    lines = ["# Rustcraft and the official game", "", *(f"- {key}: {value}" for key, value in about.items()), ""]
    lines += [*markdown(domain_rows(results, faults)), "", *markdown([["scene", "result", "events", ""], *scene_rows(results)]), ""]
    for r in results:
        if r.differences:
            lines += [f"## {r.name}", "", f"`{replay(r.name)}`", ""]
            lines += [f"- {describe(name, d)}; {d.count} in all" for name, d in r.differences.items()] + [""]
    lines += ["## Not compared: not held by our side, or by the game where it is said", ""]
    lines += [f"- {r.name}: {', '.join(r.not_held)}" for r in results if r.not_held] + [""]
    lines += ["## Failures", "", *(f"- {line}" for line in failed or ["none"]), ""]
    (folder / "report.md").write_text("\n".join(lines), encoding="utf-8")


def markdown(rows: list[list[str]]) -> list[str]:
    head, *rest = [f"| {' | '.join(cell.replace('|', chr(92) + '|') for cell in row)} |" for row in rows]
    return [head, "|---" * len(rows[0]) + "|", *rest]
