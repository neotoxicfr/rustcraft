"""Callers of a function in a samply profile, weighted by CPU time:

    python tools/callers.py profile.json.gz pattern [.map file] [depth] [--whole-profile]

For the samples whose stack contains a function whose name contains `pattern`, prints the most
frequent caller chains (from the nearest to the farthest). Same threads (`PROFIL_FIL`), same symbols
and same measurement window as `cpu_profile.py`.
"""
import collections
import os
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import window  # noqa: E402

args, everything = window.strip_flag(sys.argv)
# cpu_profile.py reads its command line when it is imported: profile, number of lines, map, flag.
sys.argv = [args[0], args[1], '1'] + args[3:4] + ['--whole-profile'] * everything
import cpu_profile  # noqa: E402

pattern = args[2]
depth = int(args[4]) if len(args) > 4 else 6
chains = collections.Counter()
total = 0
for th in cpu_profile.threads:
    for names, w in cpu_profile.stacks(th):
        for i, n in enumerate(names):
            if pattern in n:
                chains[' <- '.join(x[:60] for x in names[i:i + depth])] += w
                total += w
                break
for c, w in chains.most_common(8):
    print(f'{w / 1000:8.1f} ms  {c}')
print(f'total {total / 1000:.1f} ms')
