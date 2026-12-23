"""Runs AtlasOracle.java with the classpath of the installed official game (development tool).

Usage: python -I tools/extractor/atlas_oracle/oracle.py table <out.txt> [pack folder, lowest first...]
       python -I tools/extractor/atlas_oracle/oracle.py list <out.txt> <atlas> <levels> <anisotropy> [pack folder...]
       python -I tools/extractor/atlas_oracle/oracle.py random <out.txt> <cases>
Same environment variables as `datafix_oracle/oracle.py`, whose search of the game this reuses.
"""

import importlib.util
import os
import subprocess
import sys
import tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent


def main() -> None:
    spec = importlib.util.spec_from_file_location("oracle", HERE.parent / "datafix_oracle" / "oracle.py")
    base = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(base)
    mc = base.game_dir()
    cp = base.classpath(mc, base.game_version())
    mode, out, *rest = sys.argv[1:]
    # The first argument after the output is the archive of the game; folders are read from another place.
    rest = [str(Path(arg).resolve()) if Path(arg).is_dir() else arg for arg in rest]
    args = [mode, str(Path(out).resolve()), *([] if mode == "random" else [cp[0]]), *rest]
    scratch = HERE.parents[2] / "target"
    scratch.mkdir(exist_ok=True)
    # Java runs in the scratch folder: the game writes its log folder where it runs, its libraries unpack there.
    with tempfile.TemporaryDirectory(prefix="atlas-oracle-", dir=scratch, ignore_cleanup_errors=True) as tmp:
        java = [base.java(mc), "-Xmx2g", f"-Djava.io.tmpdir={tmp}", "-cp", os.pathsep.join(cp)]
        cmd = [*java, str(HERE / "AtlasOracle.java"), *args]
        code = subprocess.run(cmd, stdin=subprocess.DEVNULL, cwd=tmp).returncode
    sys.exit(code)


if __name__ == "__main__":
    main()
