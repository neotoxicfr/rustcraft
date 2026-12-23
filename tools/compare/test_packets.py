"""Tests of the comparison of packets (`python -I tools/compare/test_packets.py`): two records with guests."""

import sys
import unittest
from pathlib import Path
from unittest import mock

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import diff_packets  # noqa: E402

STILL = "0 b 0 0 0 minecraft:air"


def line(tick: int, kind: str, body: str, guest="Walker", way="<", phase="play") -> str:
    return f"{tick} p {guest} {way} {phase} {kind} {body}"


def text(*lines: str) -> str:
    return "\n".join([STILL, *lines]) + "\n"


def differences(one: list[str], other: list[str]) -> dict[str, tuple]:
    found = diff_packets.compare(text(*one), text(*other)).differences
    return {name: (d.tick, d.where, d.reference, d.ours, d.count) for name, d in found.items()}


class Packets(unittest.TestCase):
    def test_the_same_packets(self):
        record = [line(1, "set_time", "7101"), line(1, "keep_alive", "2b05", way=">"), line(2, "bundle_delimiter", "00")]
        self.assertEqual(differences(record, record), {})
        self.assertEqual(diff_packets.compare(text(*record), text(*record)).events, 3)

    def test_the_rest_of_the_record_counts_too(self):
        one = text(line(1, "set_time", "7101"))
        self.assertEqual(list(diff_packets.compare(one, one.replace(STILL, "0 b 0 0 0 minecraft:stone")).differences), ["block"])

    def test_the_first_byte_which_differs(self):
        found = differences([line(3, "set_time", "710102")], [line(3, "set_time", "710103")])
        self.assertEqual(found, {"set_time.bytes": (3, "byte 2", "02", "03", 1)})

    def test_a_packet_late_missing_or_too_many(self):
        one = [line(3, "set_time", "7101"), line(4, "set_health", "6605"), line(5, "login_finished", "0201", phase="login")]
        other = [line(5, "set_time", "7101"), line(6, "player_abilities", "4000", way=">")]
        self.assertEqual(
            differences(one, other),
            {
                "set_time.tick": (3, "", "tick 3", "tick 5", 1),
                "set_health.missing": (4, "", "6605", "nothing", 1),
                "login.login_finished.missing": (5, "", "0201", "nothing", 1),
                ">player_abilities.extra": (6, "", "nothing", "4000", 1),
            },
        )

    def test_packets_are_compared_by_what_they_are_about(self):
        # Entities 1 and 300; the second differs, the first is absent: nothing is paired across.
        one = [line(1, "rotate_head", "530110"), line(1, "rotate_head", "53ac0210")]
        found = differences(one, [line(1, "rotate_head", "53ac0220")])
        self.assertEqual(set(found), {"rotate_head.missing", "rotate_head.bytes"})
        self.assertEqual(found["rotate_head.missing"][1], "entity 1")
        self.assertEqual(found["rotate_head.bytes"][1], "entity 300 byte 3")
        chunk = line(1, "level_chunk_with_light", "2d00000002ffffffff00")
        self.assertEqual(differences([chunk], [])["level_chunk_with_light.missing"][1], "chunk 2 -1")

    def test_the_order_matters_between_packets_about_the_same_thing(self):
        add, data, other = line(1, "add_entity", "0105"), line(1, "set_entity_data", "6305ff"), line(1, "rotate_head", "530600")
        self.assertEqual(differences([add, data, other], [other, add, data]), {})
        found = differences([add, data], [data, add])
        self.assertEqual(found, {"set_entity_data.order": (1, "entity 5", "after add_entity", "before add_entity", 1)})
        # Two of the same: no first.
        self.assertEqual(differences([data, data], [data, data]), {})

    def test_the_fields_which_differ_have_a_name_each(self):
        values = {"01": [("id", "1"), ("list[0].x", "2"), ("list[1].x", "3")], "02": [("id", "1"), ("list[0].x", "2"), ("list[1].x", "4")]}
        told = lambda client, record, lines: {n: values[record.splitlines()[n - 1][-2:]] for n in lines}
        with mock.patch.object(diff_packets, "fields", told):
            found = differences([line(1, "set_objective", "6a01")], [line(1, "set_objective", "6a02")])
        self.assertEqual(found, {"set_objective.list[].x": (1, "list[1].x", "3", "4", 1)})

    def test_what_is_not_read_is_told(self):
        one = [line(t, "set_time", f"71{t:02x}") for t in range(diff_packets.FIELDS_OF + 3)]
        other = [line(t, "set_time", f"71{t:02x}ff") for t in range(diff_packets.FIELDS_OF + 3)]
        found = differences(one, other)
        self.assertEqual((found["set_time.bytes"][4], found["set_time.unread"][4]), (diff_packets.FIELDS_OF, 3))

    def test_a_line_which_is_not_a_packet(self):
        for bad in (line(1, "set_time", "7"), line(1, "set_time", "71", way="="), "1 p Walker < play set_time"):
            with self.subTest(bad), self.assertRaises(ValueError):
                diff_packets.compare(text(bad), text(bad))

    def test_the_table(self):
        one = text(line(1, "set_time", "7101"), line(2, "set_time", "7102"), line(2, "set_health", "66"))
        other = text(line(1, "set_time", "7101"), line(2, "set_time", "7103"))
        rows = diff_packets.table(one, other, diff_packets.compare(one, other))
        self.assertEqual(rows[2], "| set_health | 1 | 0 | 0 | set_health.missing: tick 2, : 66 / nothing |")
        self.assertEqual(rows[3], "| set_time | 2 | 2 | 1 | set_time.bytes: tick 2, byte 1: 02 / 03 |")


if __name__ == "__main__":
    unittest.main()
