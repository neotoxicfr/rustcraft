"""Summary of a RUSTCRAFT_TRACE trace, segment by segment (one segment per teleport):
heights, mean horizontal speed, vertical speed, successive peaks (bounces), yaw after the teleport."""
import math
import sys

segs, cur = [], None
for line in open(sys.argv[1], encoding='utf-8'):
    if not line.endswith('\n'):
        break  # last line, cut when the client was closed
    f = line.split()
    if f and f[0] == 'tp':
        cur = {'tp': tuple(map(float, f[1:4])), 'yaw': float(f[4]) if len(f) > 4 else None, 'ticks': []}
        segs.append(cur)
    elif cur is not None and len(f) == 7:
        cur['ticks'].append(tuple(map(float, f)))

for s in segs:
    t = s['ticks']
    if not t:  # e.g. a correction received just before the client was closed
        print(f"tp {s['tp']}  no tick recorded")
        continue
    hs = sum(math.hypot(a[3], a[5]) for a in t) / len(t) * 20
    ys = [a[1] for a in t]
    yaw = '' if s['yaw'] is None else f" yaw {s['yaw']:.1f}"
    print(f"tp {s['tp']}{yaw}  {len(t)} ticks  y {min(ys):.3f}..{max(ys):.3f}  v_h avg {hs:.2f} m/s  "
          f"vy {min(a[4] for a in t):.3f}..{max(a[4] for a in t):.3f}")
    tops = [round(b[1], 3) for a, b in zip(t, t[1:]) if a[4] > 0 >= b[4]]
    if tops:
        print('   peaks', tops[:8])
