"""Version of the game Rustcraft reproduces, read from its one source, `crates/rc-data/src/game.rs`:
`VERSION`, `PROTOCOL`, `DATA_VERSION`, `RESOURCE_PACK` and `DATA_PACK` ((major, minor) of the packs).

    python -I tools/game_version.py     prints VERSION
"""
import ast, re
from pathlib import Path

SOURCE = Path(__file__).resolve().parents[1] / "crates" / "rc-data" / "src" / "game.rs"
_values = {name: ast.literal_eval(value) for name, value in
           re.findall(r"^pub const (\w+): [^=]+ = (.+);$", SOURCE.read_text(encoding="utf-8"), re.M)}
VERSION = _values["VERSION"]
PROTOCOL = _values["PROTOCOL"]
DATA_VERSION = _values["DATA_VERSION"]
RESOURCE_PACK = _values["RESOURCE_PACK"]
DATA_PACK = _values["DATA_PACK"]

if __name__ == "__main__":
    print(VERSION)
