# Imported into flat-to-3d (GPL-3.0-only).
# Source: https://github.com/ahvonenj/ds2-arachnophobia-mod @ edc1cf3e41cea4a4864d89af1d4cb5ab5a9b2ecd
# Upstream path: tools/check_patterns.py
# License: GPL-3.0
# Credit: ahvonenj

"""Check the mod's two code patterns against a DS2.exe (read-only), for example after a game update.

Usage: check_patterns.py <DS2.exe>

Each pattern must match exactly once; the exit code is 1 if one does not. The first pattern is essential: without
it the mod is inactive on that game version. The second is only used when the mod is loaded after the game has
started. Note that this script scans the file on disk while the mod scans the loaded image; a pattern that matches
here matches there too unless the executable is packed. Patterns live in src/main.cpp (kSigConstructor / kSigInstance).
"""
import re
import sys

PATTERNS = {
    'StreamingManager::StreamingManager (kSigConstructor)':
        '48 89 5C 24 08 48 89 6C 24 10 48 89 74 24 18 48 89 7C 24 20 41 56 48 83 EC 20 33 ED 48 8D 05',
    'StreamingManager instance store (kSigInstance)':
        '48 89 05 ? ? ? ? E8 ? ? ? ? 33 D2 41 B8 F8 0A 00 00 48 8B C8 48 8B D8 E8',
}


def to_regex(pattern):
    out = b''
    for token in pattern.split():
        out += b'.' if token.startswith('?') else re.escape(bytes([int(token, 16)]))
    return re.compile(out, re.DOTALL)


def main():
    if len(sys.argv) != 2:
        raise SystemExit(__doc__)
    data = open(sys.argv[1], 'rb').read()
    ok = True
    for name, pattern in PATTERNS.items():
        hits = [m.start() for m in to_regex(pattern).finditer(data)]
        ok &= len(hits) == 1
        print(f'{name}: {len(hits)} match(es) at file offset {[hex(h) for h in hits[:5]]}')
    print('OK' if ok else 'NOT OK: every pattern must match exactly once')
    sys.exit(0 if ok else 1)


if __name__ == '__main__':
    main()
