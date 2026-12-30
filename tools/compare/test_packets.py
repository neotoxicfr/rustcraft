"""Tests of the comparison of packets (`python -I tools/compare/test_packets.py`): two records with guests."""

import sys
import unittest
from pathlib import Path
from unittest import mock

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import diff_packets  # noqa: E402
import packet_blocks  # noqa: E402
import packet_light  # noqa: E402

STILL = "0 b 0 0 0 minecraft:air"


def line(tick: int, kind: str, body: str, guest="Walker", way="<", phase="play") -> str:
    return f"{tick} n {guest} {way} {phase} {kind} {body}"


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
        # So does it between those about nothing in particular.
        time, health = line(1, "set_time", "7101"), line(1, "set_health", "6605")
        self.assertEqual(list(differences([time, health], [health, time])), ["set_health.order"])
        # Two of the same: no first.
        self.assertEqual(differences([data, data], [data, data]), {})

    def test_the_fields_which_differ_have_a_name_each(self):
        values = {"01": [("id", "1"), ("list[0].x", "2"), ("list[1].x", "3")], "02": [("id", "1"), ("list[0].x", "2"), ("list[1].x", "4")]}
        told = lambda client, record, lines: {n: values[record.splitlines()[n - 1][-2:]] for n in lines}
        with mock.patch.object(diff_packets, "fields", told):
            found = differences([line(1, "set_objective", "6a01")], [line(1, "set_objective", "6a02")])
        self.assertEqual(found, {"set_objective.list[].x": (1, "list[1].x", "3", "4", 1)})

    def test_the_elements_of_a_set_have_no_order(self):
        def told(client, record, lines):
            # Each byte after the type: an attribute and how many modifiers it has.
            bodies = {n: bytes.fromhex(record.splitlines()[n - 1].split(" ")[-1])[3:] for n in lines}
            each = lambda i, b: [(f"attributes[{i}].id", str(b >> 4))] + [(f"attributes[{i}].modifiers[{k}]", "x") for k in range(b & 15)]
            return {n: [f for i, b in enumerate(body) for f in each(i, b)] for n, body in bodies.items()}

        record = lambda tick, *attributes: [line(tick, "update_attributes", "860105" + "".join(attributes))]
        with mock.patch.object(diff_packets, "fields", told):
            self.assertEqual(differences(record(1, "10", "22", "31"), record(1, "31", "10", "22")), {})
            late = differences(record(1, "10", "22"), record(2, "22", "10"))
            self.assertEqual(late, {"update_attributes.tick": (1, "entity 5", "tick 1", "tick 2", 1)})
            other = differences(record(1, "10", "22"), record(1, "22", "11"))
            self.assertEqual(list(other), ["update_attributes.attributes[].modifiers[]"])

    def test_the_light_is_what_a_client_makes_of_it(self):
        dark, day, dusk = bytes(2048), b"\xff" * 2048, bytes(128) + b"\xff" * 1920
        sheets = lambda told: {name: value.hex() for name, value in told.items()}

        def chunk(sky: dict[int, bytes], block: dict[int, bytes], darkness=(0, 0), whole=True) -> str:
            # A heightmap of one long, three bytes of sections, a sign with a line and a list of numbers.
            tag = "0a" + "080004" + b"line".hex() + "0002" + b"up".hex() + "090004" + b"list".hex() + "0300000002" + "00000007" * 2 + "00"
            blocks = "2e" + "00000002" + "ffffffff" + "01" + "0101" + "00" * 8 + "03aabbcc" + "01" + "11ffc4" + "8101" + tag
            masks = (sum(1 << i for i in sky), sum(1 << i for i in block), *darkness)
            told = "".join(f"01{m:02x}" if m else "00" for m in masks)
            each = lambda side: f"{len(side):02x}" + "".join("8010" + side[i].hex() for i in sorted(side))
            return (blocks if whole else "310205") + told + each(sky) + each(block)

        read = packet_light.understood(True, chunk({1: dusk}, {}))
        self.assertEqual(read, (chunk({}, {})[: -2 * 6], sheets({"light.sky[0]": dark, "light.sky[1]": dusk})))
        # Written in full, or left to the client: the same light.
        full = chunk({1: dusk, 2: day}, {}, darkness=(1, 7))
        record = lambda body, tick=1: [line(tick, "level_chunk_with_light", body)]
        self.assertEqual(differences(record(chunk({1: dusk}, {})), record(full)), {})
        self.assertEqual(list(differences(record(chunk({1: dusk}, {})), record(full, 2))), ["level_chunk_with_light.tick"])
        # A lamp, a hole in the ground: not the same.
        for other, name in (chunk({1: dusk}, {1: dusk}), "block"), (chunk({1: day}, {}), "sky"):
            self.assertEqual(list(differences(record(full), record(other))), [f"level_chunk_with_light.light.{name}[]"])
        # An update only tells the sheets it holds.
        self.assertEqual(packet_light.understood(False, chunk({3: day}, {}, (0, 2), whole=False))[1], sheets({"light.sky[3]": day, "light.block[1]": dark}))

    def test_the_blocks_are_those_a_client_puts_down(self):
        def section(palette: list[int], cells: list[int], counts="00100000") -> str:
            # Four bits a block, sixteen a long; the same biome everywhere.
            longs = [sum(palette.index(v) << 4 * k for k, v in enumerate(cells[i : i + 16])) for i in range(0, 4096, 16)]
            return counts + f"04{len(palette):02x}" + "".join(f"{v:02x}" for v in palette) + b"".join(l.to_bytes(8, "big") for l in longs).hex() + "0028"

        def chunk(sections: str, x=2) -> str:
            size = len(sections) // 2
            return "2e" + f"{x:08x}" + "ffffffff" + "00" + f"{size & 127 | 128:02x}{size >> 7:02x}" + sections + "00" + "00" * 6

        ground = [9] * 256 + [0] * 3840
        new, read = section([0, 9], ground), section([9, 0], ground)
        rest, told = packet_blocks.understood(chunk(new + "0000000000000028")[:-12])
        self.assertEqual(rest, "2e" + "00000002" + "ffffffff" + "00" + "00")
        self.assertEqual(told["sections[0].blocks"], "0009" * 256 + "0000" * 3840)
        self.assertEqual([told[f"sections[1].{of}"] for of in ("counts", "blocks", "biomes")], ["00000000", "0000" * 4096, "0028" * 64])
        record = lambda sections: [line(1, "level_chunk_with_light", chunk(sections))]
        self.assertEqual(differences(record(new), record(read)), {})
        for other in section([0, 9], [9] * 255 + [0] * 3841), section([0, 9], ground, "00110000"), section([0, 8], [8] * 256 + [0] * 3840):
            self.assertEqual(len(differences(record(new), record(other))), 1)
        # Without a palette, sixteen bits a block.
        plain = "00100000" + "10" + "0009" * 256 + "0000" * 3840 + "0028"
        self.assertEqual(differences(record(new), record(plain)), {})

    def test_a_chunk_may_leave_for_one_as_near(self):
        chunk = lambda tick, x, z: line(tick, "level_chunk_with_light", f"2e{x & 0xffffffff:08x}{z & 0xffffffff:08x}00")
        middle = line(1, "set_chunk_cache_center", "60ffffffff0f02")
        one = [middle, chunk(1, 0, 2), chunk(1, -1, 3), chunk(2, -2, 2), chunk(2, 1, 2)]
        other = [middle, chunk(1, 0, 2), chunk(1, -2, 2), chunk(2, -1, 3), chunk(2, 1, 2)]
        found = differences(one, other)
        self.assertEqual({name: d[4] for name, d in found.items()}, {"level_chunk_with_light.exchanged": 2})
        # For one farther away, or for none: late.
        far = [middle, chunk(1, 0, 2), chunk(1, 1, 2), chunk(2, -2, 2), chunk(2, -1, 3)]
        self.assertEqual(list(differences(one, far)), ["level_chunk_with_light.tick"])
        self.assertEqual(list(differences(one, [*one[:2], chunk(2, -1, 3), *one[3:]])), ["level_chunk_with_light.tick"])

    def test_the_seed_of_a_sound_is_not_compared(self):
        sound = lambda pitch, seed: [line(1, "sound", f"77fc05{pitch}{seed:016x}")]
        self.assertEqual(differences(sound("3f80", 1), sound("3f80", 2)), {})
        self.assertEqual(list(differences(sound("3f80", 1), sound("3f00", 1))), ["sound.bytes"])

    def test_what_is_not_read_is_told(self):
        one = [line(t, "set_time", f"71{t:02x}") for t in range(diff_packets.FIELDS_OF + 3)]
        other = [line(t, "set_time", f"71{t:02x}ff") for t in range(diff_packets.FIELDS_OF + 3)]
        found = differences(one, other)
        self.assertEqual((found["set_time.bytes"][4], found["set_time.unread"][4]), (diff_packets.FIELDS_OF, 3))

    def test_a_line_which_is_not_a_packet(self):
        for bad in (line(1, "set_time", "7"), line(1, "set_time", "71", way="="), "1 n Walker < play set_time"):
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
