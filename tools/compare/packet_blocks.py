"""The sections of a chunk packet as a client understands them, for `diff_packets.py`.

A section names its blocks by a palette of its own, whose order (and entries which no longer serve) only tell how the
section was filled: a new one begins by air, one read from the disk by its first block. Two sections with the same block
in every place are the same for a client, whichever way they are packed.
"""

import functools

from packet_light import number

# Of a section: its blocks, then its biomes by four blocks a side. Bits of a cell, by those told, when there is a palette.
BLOCKS, BIOMES = (4096, {**dict.fromkeys(range(1, 5), 4), **{i: i for i in range(5, 9)}}), (64, {i: i for i in range(1, 4)})


def understood(before: str) -> tuple[str, dict[str, str]]:
    """The bytes of a whole chunk before its light, its sections apart, and those by name: two counts, a number of four
    digits a cell. ValueError or IndexError if they are not in that form."""
    b = bytes.fromhex(before)
    maps, at = number(b, number(b, 0)[1] + 8)
    for _ in range(maps):
        longs, at = number(b, number(b, at)[1])
        at += 8 * longs
    size, start = number(b, at)
    end = start + size
    if end > len(b):
        raise ValueError("less than its sections")
    sections, i, now = {}, 0, start
    while now < end:
        sections[f"sections[{i}].counts"] = b[now : now + 4].hex()
        now += 4
        for name, (cells, widths) in ("blocks", BLOCKS), ("biomes", BIOMES):
            sections[f"sections[{i}].{name}"], now = container(b, now, cells, widths)
        i += 1
    if now != end:
        raise ValueError("sections of another size")
    return (b[:at] + b[end:]).hex(), sections


def container(b: bytes, at: int, cells: int, widths: dict[int, int]) -> tuple[str, int]:
    bits, at = b[at], at + 1
    if not bits:
        value, at = number(b, at)
        return f"{value:04x}" * cells, at
    palette = None
    if bits in widths:
        bits, (count, at), palette = widths[bits], number(b, at), []
        for _ in range(count):
            value, at = number(b, at)
            palette.append(value)
        palette = tuple(palette)
    end = at + 8 * -(-cells // (64 // bits))
    if end > len(b):
        raise ValueError("less than its cells")
    return unpacked(b[at:end], cells, bits, palette), end


@functools.lru_cache(4096)
def unpacked(data: bytes, cells: int, bits: int, palette: tuple[int, ...] | None) -> str:
    each, mask, found = 64 // bits, (1 << bits) - 1, []
    for i in range(0, len(data), 8):
        long = int.from_bytes(data[i : i + 8], "big")
        found += [long >> bits * k & mask for k in range(each)]
    named = found[:cells] if palette is None else [palette[v] for v in found[:cells]]
    return "".join(f"{v:04x}" for v in named)
