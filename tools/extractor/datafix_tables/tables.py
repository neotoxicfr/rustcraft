"""Runs DatafixTablesExtractor.java with the classpath of the installed official game.

Usage: python -I tools/extractor/datafix_tables/tables.py <output.nbt>
Game folder, version and Java: found as by ../datafix_oracle/oracle.py.
"""

import os
import subprocess
import sys
import tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "datafix_oracle"))
import oracle  # noqa: E402

mc = oracle.game_dir()
cp = os.pathsep.join(oracle.classpath(mc, os.environ.get("RUSTCRAFT_ORACLE_VERSION", "26.3")))
cmd = [oracle.java(mc), "-cp", cp, str(HERE / "DatafixTablesExtractor.java"), *map(os.path.abspath, sys.argv[1:])]
# The game writes its log folder where it runs.
scratch = HERE.parents[2] / "target"
scratch.mkdir(exist_ok=True)
with tempfile.TemporaryDirectory(prefix="datafix-tables-", dir=scratch) as tmp:
    code = subprocess.run(cmd, stdin=subprocess.DEVNULL, cwd=tmp).returncode
sys.exit(code)
