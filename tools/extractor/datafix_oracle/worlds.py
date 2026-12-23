"""World folders for the reference converter: region files, and the differences between two worlds."""

import gzip
import json
import struct
import zlib
from pathlib import Path

import nbt

SECTOR = 4096
SHOWN = 20  # differences printed per file
KINDS = {"region": "chunk", "entities": "entity_chunk", "poi": "poi_chunk"}


def dimension(folder: Path) -> str:
    """The dimension of a `region`, `entities` or `poi` folder, given from the world's own folder."""
    match folder.parts[:-1]:
        case ():
            return "minecraft:overworld"
        case ("DIM-1",):
            return "minecraft:the_nether"
        case ("DIM1",):
            return "minecraft:the_end"
        case ("dimensions", namespace, *path) if path:
            return f"{namespace}:{'/'.join(path)}"
    raise ValueError(f"{folder}: not a dimension of a world")


def read_region(path: Path):
    """(x, z) in the region and value of every chunk, in the order of the file's table."""
    raw = path.read_bytes()
    _, region_x, region_z, _ = path.name.split(".")
    for i in range(min(len(raw), SECTOR) // 4):
        start = int.from_bytes(raw[i * 4 : i * 4 + 3], "big") * SECTOR
        if not start:
            continue
        x, z = i % 32, i // 32
        try:
            size, scheme = struct.unpack_from(">iB", raw, start)
            data = raw[start + 5 : start + 4 + size]
            if scheme & 0x80:  # too large for the region: in a file of its own
                name = f"c.{int(region_x) * 32 + x}.{int(region_z) * 32 + z}.mcc"
                data = path.with_name(name).read_bytes()
            match scheme & 0x7F:
                case 1:
                    data = gzip.decompress(data)
                case 2:
                    data = zlib.decompress(data)
                case 3:
                    pass
                case other:
                    raise ValueError(f"compression {other} is not read here")
            yield (x, z), nbt.from_bytes(data, named=True)
        except (ValueError, OSError, EOFError, struct.error, zlib.error) as e:
            raise ValueError(f"{path}, chunk {x} {z}: {e}") from e


def write_region(path: Path, chunks: dict) -> None:
    table, body = bytearray(2 * SECTOR), bytearray()
    for (x, z), value in chunks.items():
        data = zlib.compress(nbt.to_bytes(value, named=True))
        block = struct.pack(">iB", len(data) + 1, 2) + data
        sectors = -(-len(block) // SECTOR)
        if sectors > 255:
            raise ValueError(f"{path}, chunk {x} {z}: too large for a region file")
        table[(z * 32 + x) * 4 : (z * 32 + x) * 4 + 4] = ((2 + len(body) // SECTOR) << 8 | sectors).to_bytes(4, "big")
        body += block.ljust(sectors * SECTOR, b"\0")
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(table + body)


def write_world(folder: Path, files: dict) -> None:
    """A world folder from its files by path: a region file is a compound of chunks by place (`"0 31"`),
    any other compound is a gzip file, a text is a file as it is."""
    for name, content in files.items():
        path = folder / name
        path.parent.mkdir(parents=True, exist_ok=True)
        if isinstance(content, str):
            path.write_text(content, encoding="utf-8", newline="\n")
        elif path.suffix == ".mca":
            write_region(path, {tuple(map(int, place.split())): chunk for place, chunk in content.items()})
        else:
            path.write_bytes(gzip.compress(nbt.to_bytes(content, named=True), mtime=0))


def read_world(folder: Path) -> dict:
    """The files of a world folder, as `write_world` takes them."""
    files = {}
    for path in sorted(p for p in folder.rglob("*") if p.is_file() and p.name != "session.lock"):
        name = path.relative_to(folder).as_posix()
        if path.suffix == ".mca":
            files[name] = {f"{x} {z}": chunk for (x, z), chunk in read_region(path)}
        elif path.suffix in (".dat", ".nbt"):
            files[name] = read_file(path)
        else:
            files[name] = path.read_text(encoding="utf-8")
    return files


def differences(left, right, at: str = ""):
    """Where two values differ. The fields of a compound have no order, the items of a list do."""
    if isinstance(left, dict) and isinstance(right, dict):
        for key in sorted(left.keys() | right.keys()):
            inner = f"{at}.{nbt.key_text(key)}" if at else nbt.key_text(key)
            if key not in right:
                yield f"{inner}: {shown(left[key])}, only in the first"
            elif key not in left:
                yield f"{inner}: {shown(right[key])}, only in the second"
            else:
                yield from differences(left[key], right[key], inner)
    elif isinstance(left, list) and isinstance(right, list) and len(left) == len(right):
        for i, (a, b) in enumerate(zip(left, right)):
            yield from differences(a, b, f"{at}[{i}]")
    elif nbt.to_bytes(left) != nbt.to_bytes(right):  # tells -0.0 from 0.0, and a byte from an int
        yield f"{at or 'the root'}: {shown(left)} / {shown(right)}"


def shown(value) -> str:
    text = nbt.one_line(value, strict=False)
    return text if len(text) <= 80 else text[:77] + "..."


def compare(left: Path, right: Path) -> int:
    """Prints the differences between two world folders; gives their number."""
    count = 0
    files = [
        {
            p.relative_to(world)
            for p in world.rglob("*")
            if p.is_file() and p.name != "session.lock" and p.suffix != ".mcc"
        }
        for world in (left, right)
    ]
    for path in sorted(files[0] | files[1]):
        found = 0
        for line in file_differences(path, left, right, files):
            found += 1
            if found <= SHOWN:
                print(f"{path.as_posix()}: {line}")
        if found > SHOWN:
            print(f"{path.as_posix()}: {found - SHOWN} more")
        count += found
    print(f"{count} differences in {len(files[0] | files[1])} files")
    return count


def file_differences(path: Path, left: Path, right: Path, files):
    if path not in files[1]:
        yield "only in the first"
    elif path not in files[0]:
        yield "only in the second"
    elif path.suffix == ".mca":
        a, b = dict(read_region(left / path)), dict(read_region(right / path))
        for x, z in sorted(a.keys() | b.keys()):
            if (x, z) not in b or (x, z) not in a:
                yield f"chunk {x} {z}: only in the {'second' if (x, z) in b else 'first'}"
            else:
                yield from (f"chunk {x} {z}: {line}" for line in differences(a[x, z], b[x, z]))
    elif path.suffix in (".dat", ".dat_old", ".nbt", ".json"):
        try:
            a, b = read_file(left / path), read_file(right / path)
        except (ValueError, EOFError, struct.error, zlib.error) as e:
            yield f"not read: {e}"
            return
        yield from differences(a, b)
    elif (left / path).read_bytes() != (right / path).read_bytes():
        yield "other content"


def read_file(path: Path):
    raw = path.read_bytes()
    if path.suffix == ".json":
        return nbt.from_json(raw.decode("utf-8"))
    return nbt.from_bytes(gzip.decompress(raw) if raw[:2] == b"\x1f\x8b" else raw, named=True)
