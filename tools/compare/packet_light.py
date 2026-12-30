"""The light of a chunk packet as a client understands it, for `diff_packets.py`.

A packet names the sheets it holds (16 blocks high, one below the world and one above), and those it says are dark. A
sheet which is not there says something too: no light from the blocks; from the sky, broad daylight above the highest
sheet told, and below it the light which comes down from the sheet above. A server which writes that sheet and one which
leaves it out light the world alike.
"""

SHEET = 2048
# The lowest blocks of a sheet, half a byte each.
FLOOR = 128


def understood(whole: bool, body: str) -> tuple[str, dict[str, str]]:
    """The bytes of the packet before its light, and its sheets by name: of a whole chunk, or only of those which changed.
    ValueError or IndexError if it is not such a packet."""
    b = bytes.fromhex(body)
    _, at = number(b, 0)
    at = after_blocks(b, at) if whole else number(b, number(b, at)[1])[1]
    before = b[:at].hex()
    masks = []
    for _ in range(4):
        size, at = number(b, at)
        masks.append(int.from_bytes(b[at : at + size], "little"))
        at += size
    sheets = []
    for mask, dark in (masks[0], masks[2]), (masks[1], masks[3]):
        count, at = number(b, at)
        told = {i: bytes(SHEET) for i in bits(dark)}
        for i in bits(mask):
            size, at = number(b, at)
            told[i] = b[at : at + size]
            at += size
            if len(told[i]) != SHEET:
                raise ValueError("a sheet of another size")
        if count != mask.bit_count():
            raise ValueError("not as many sheets as told")
        sheets.append(told)
    if at != len(b):
        raise ValueError("more than the light")
    sky, block = sheets
    if whole:
        sky, block = from_the_sky(sky), {i: s for i, s in block.items() if any(s)}
    return before, {f"light.{kind}[{i}]": s.hex() for kind, told in (("sky", sky), ("block", block)) for i, s in sorted(told.items())}


def from_the_sky(told: dict[int, bytes]) -> dict[int, bytes]:
    every, above = {}, None
    for i in range(max(told, default=-1), -1, -1):
        above = every[i] = told[i] if i in told else above[:FLOOR] * (SHEET // FLOOR)
    # Broad daylight up there, written or not.
    for i in sorted(every, reverse=True):
        if every[i] != b"\xff" * SHEET:
            break
        del every[i]
    return every


def bits(mask: int) -> list[int]:
    return [i for i in range(mask.bit_length()) if mask >> i & 1]


def number(b: bytes, at: int) -> tuple[int, int]:
    """A number of variable length and where it ends."""
    value = shift = 0
    while True:
        value |= (b[at] & 127) << shift
        shift, at = shift + 7, at + 1
        if b[at - 1] < 128:
            return value, at


def after_blocks(b: bytes, at: int) -> int:
    """Position, heightmaps, sections, block entities."""
    maps, at = number(b, at + 8)
    for _ in range(maps):
        longs, at = number(b, number(b, at)[1])
        at += 8 * longs
    size, at = number(b, at)
    entities, at = number(b, at + size)
    for _ in range(entities):
        at = number(b, at + 3)[1]
        at = after_tag(b, at + 1, b[at])
    return at


# Sizes of the tags of one size, by type; of an element of the arrays.
FIXED = {0: 0, 1: 1, 2: 2, 3: 4, 4: 8, 5: 4, 6: 8}
ARRAYS = {7: 1, 11: 4, 12: 8}


def after_tag(b: bytes, at: int, kind: int) -> int:
    """Where the value of a tag of this type ends."""
    if kind in FIXED:
        return at + FIXED[kind]
    if kind in ARRAYS:
        return at + 4 + ARRAYS[kind] * int.from_bytes(b[at : at + 4], "big")
    if kind == 8:
        return at + 2 + int.from_bytes(b[at : at + 2], "big")
    if kind == 9:
        element, count, at = b[at], int.from_bytes(b[at + 1 : at + 5], "big"), at + 5
        for _ in range(count):
            at = after_tag(b, at, element)
        return at
    if kind == 10:
        while b[at]:
            name = after_tag(b, at + 1, 8)
            at = after_tag(b, name, b[at])
        return at + 1
    raise ValueError(f"a tag of type {kind}")
