"""Runs ItemOracle.java with the classpath of the installed official game (development tool).

Usage: python -I tools/extractor/item_oracle/oracle.py <requests.tsv> <answers.tsv>
Same environment variables as `datafix_oracle/oracle.py`, whose search of the game this reuses.
"""

import importlib.util
import os
import subprocess
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent


def main() -> None:
    spec = importlib.util.spec_from_file_location("oracle", HERE.parent / "datafix_oracle" / "oracle.py")
    base = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(base)
    mc = base.game_dir()
    version = os.environ.get("RUSTCRAFT_ORACLE_VERSION", "26.3")
    cp = os.pathsep.join(base.classpath(mc, version))
    cmd = [base.java(mc), "-Xmx1g", "-cp", cp, str(HERE / "ItemOracle.java"), *sys.argv[1:]]
    sys.exit(subprocess.run(cmd, stdin=subprocess.DEVNULL).returncode)


if __name__ == "__main__":
    main()
