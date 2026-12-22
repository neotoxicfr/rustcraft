"""Text summary of a samply profile (`samply record --save-only --unstable-presymbolicate`):
CPU split by thread, then self time and inclusive time per function, on the busiest thread, or
`PROFIL_FIL=<index>`, `PROFIL_FIL=<start of name>` (all the threads with that name) or
`PROFIL_FIL=all` (the whole process).

    python tools/cpu_profile.py profile.json.gz [number of lines] [.map file] [--whole-profile]

Only the scene's measurement window counts (`window.json` written by `tools/bench/scenes.py` next
to the profile); `--whole-profile` keeps the startup too.
"""
import bisect
import collections
import gzip
import json
import os
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import window  # noqa: E402

argv, everything = window.strip_flag(sys.argv)
path = argv[1]
top = int(argv[2]) if len(argv) > 2 else 25
win = window.load(path, everything)
prof = json.load(gzip.open(path))
for t in prof['threads']:
    t['_w'] = window.weights(t, win)
syms_path = path.replace('.json.gz', '.json.syms.json')
# Symbols of an older recording with the same name: wrong names outside our code.
if os.path.getmtime(syms_path) < os.path.getmtime(path) - 60:
    sys.exit(f'{syms_path} is older than the profile: record with --unstable-presymbolicate')
syms = json.load(open(syms_path, encoding='utf-8'))
names = syms['string_table']


def debug_id_key(debug_id):
    """One spelling of a module's debug id: the symbol file writes it hyphenated (age after a last
    hyphen, left out when 0), the profile in the breakpad form (32 hex digits then the age)."""
    s = (debug_id or '').replace('-', '').upper()
    return s + '0' if len(s) == 32 else s


# Symbols per module build (debug id, not name: another build of the same exe has other addresses).
# `known_addresses` = the addresses samply resolved itself; `size` is absent when samply does not know it.
tables = {}
for lib in syms['data']:
    table = lib['symbol_table']
    rows = sorted(((r['rva'], r.get('size'), names[r['symbol']]) for r in table), key=lambda r: r[0])
    known = {rva: names[table[i]['symbol']] for rva, i in lib.get('known_addresses', [])}
    tables[debug_id_key(lib['debug_id'])] = (known, [r[0] for r in rows], rows)


# .map file of the MSVC linker (`-C link-arg=/MAP:<file>`): names of our functions when the .pdb
# only gives addresses (rva = "Rva+Base" column minus the image base).
mapped = None
if len(argv) > 3:
    rows = []
    for line in open(argv[3], encoding='utf-8', errors='replace'):
        f = line.split()
        if len(f) >= 4 and ':' in f[0] and len(f[2]) == 16:
            try:
                rows.append((int(f[2], 16) - 0x140000000, f[1]))
            except ValueError:
                pass
    rows.sort()
    mapped = ([r[0] for r in rows], rows)


def demangle(name):
    """Approximate demangling of Rust's legacy scheme (_ZN…E)."""
    if not name.startswith('_ZN'):
        return name
    s, i, parts = name[3:], 0, []
    while i < len(s) and s[i].isdigit():
        j = i
        while s[j].isdigit():
            j += 1
        n = int(s[i:j])
        parts.append(s[j:j + n])
        i = j + n
    if parts and parts[-1].startswith('h') and len(parts[-1]) == 17:
        parts.pop()
    return '::'.join(parts).replace('$LT$', '<').replace('$GT$', '>').replace('$u20$', ' ').replace('..', '::')


def symbol(lib, lib_id, addr):
    # The map describes our executable only (same rule as hot_map.py); other modules keep theirs.
    if mapped and lib.lower().startswith('rustcraft'):
        i = bisect.bisect_right(mapped[0], addr) - 1
        if i >= 0 and addr - mapped[0][i] < 0x100000:
            return demangle(mapped[1][i][1])
    t = tables.get(lib_id)
    if not t:
        return f'{lib}+{addr:#x}'
    known, starts, rows = t
    if addr in known:
        return known[addr]
    i = bisect.bisect_right(starts, addr) - 1
    if i >= 0 and addr < rows[i][0] + (rows[i][1] or 1):  # unknown size: the exact address only
        return rows[i][2]
    return f'{lib}+{addr:#x}'


thread_sel = os.environ.get('PROFIL_FIL')  # thread index, `all` = every thread (otherwise the busiest)
def cpu_of(t):
    return sum(x or 0 for x in t['_w'])


libs = [(l['debugName'], debug_id_key(l.get('breakpadId'))) for l in prof['libs']]
total_cpu = sum(cpu_of(t) for t in prof['threads']) or 1

if thread_sel == 'all':
    threads = prof['threads']
elif thread_sel and not thread_sel.isdigit():
    # Thread name (or start of a name): all the threads that carry it (meshing pool, server…).
    threads = [t for t in prof['threads'] if t['name'].startswith(thread_sel)]
else:
    # By default, the thread that used the most CPU (idle samples do not count).
    threads = [prof['threads'][int(thread_sel)] if thread_sel else max(prof['threads'], key=cpu_of)]


def stacks(th):
    """(names of the stack from the running function outwards, CPU weight) of each sample of the
    thread that counts: with CPU time and inside the measurement window."""
    st, ft, fn, rt = th['stackTable'], th['frameTable'], th['funcTable'], th['resourceTable']
    frame_name = []
    for f in range(ft['length']):
        res = fn['resource'][ft['func'][f]]  # -1: frame without a module
        lib = libs[rt['lib'][res]] if res is not None and res >= 0 and rt['lib'][res] is not None else ('?', None)
        frame_name.append(symbol(*lib, ft['address'][f]))
    for s, w in zip(th['samples']['stack'], th['_w']):
        w = w or 0
        if s is None or w == 0:
            continue
        names = []
        while s is not None:
            names.append(frame_name[st['frame'][s]])
            s = st['prefix'][s]
        yield names, w


if __name__ == '__main__':
    # CPU split by thread (the pool's threads grouped by name).
    by_name = collections.Counter()
    for t in prof['threads']:
        by_name[t['name'].rstrip('0123456789')] += cpu_of(t)
    print('--- CPU per thread ---')
    for name, c in by_name.most_common(12):
        print(f'{100 * c / total_cpu:5.1f} %  {name}')

    self_t, incl = collections.Counter(), collections.Counter()
    n = 0
    for th in threads:
        for names, w in stacks(th):
            n += w
            self_t[names[0]] += w
            for name in dict.fromkeys(names):  # a recursive function counts once per sample
                incl[name] += w
    n = n or 1
    th = {'name': 'all threads' if thread_sel == 'all' else f"{threads[0]['name'] if threads else '?'} ({len(threads)} thread(s))"}

    short = lambda x: (x[:110] + '…') if len(x) > 111 else x
    print(f'{n} µs CPU ({th["name"]}); ' + (f'window {win[0] / 1e3:.0f}-{win[1] / 1e3:.0f} s' if win else 'whole profile'))
    print('--- self time ---')
    for name, c in self_t.most_common(top):
        print(f'{100 * c / n:5.1f} %  {short(name)}')
    print('--- inclusive time ---')
    for name, c in incl.most_common(top):
        print(f'{100 * c / n:5.1f} %  {short(name)}')
