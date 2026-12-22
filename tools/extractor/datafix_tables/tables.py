"""Runs DatafixTablesExtractor.java with the classpath of the installed official game.

Usage: python -I tools/extractor/datafix_tables/tables.py <output.nbt>
Game folder, version and Java: found as by ../datafix_oracle/oracle.py.
"""

import os
import subprocess
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "datafix_oracle"))
import oracle  # noqa: E402

mc = oracle.game_dir()
cp = os.pathsep.join(oracle.classpath(mc, os.environ.get("RUSTCRAFT_ORACLE_VERSION", "26.3")))
cmd = [oracle.java(mc), "-cp", cp, str(HERE / "DatafixTablesExtractor.java"), *sys.argv[1:]]
sys.exit(subprocess.run(cmd, stdin=subprocess.DEVNULL).returncode)
