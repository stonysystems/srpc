# K161, census: classify every user-written `T& operator=(...) { ... }` body in the given
# .cppm files or directories (= default and = delete have no body and are skipped):
#   destroy-first  runs this->~T() and reads `other` after it (no _rusty_rhs before it)
#   take-first     takes the right side into _rusty_rhs before this->~T()
#   other          never runs this->~
# It prints one line per destroy-first or take-first operator and a total per root.
# With --modmap <file> (a CMake build's goal0-battery-modules.modmap), a line is marked
# [built] when the file's `export module` name is one the build compiles.
# Usage: census.py [--modmap <file>] <root>...
import pathlib
import re
import sys

OPERATOR = re.compile(r'(\w+)&\s+operator=\(\s*(const\s+)?(\w+)(&&|&)\s*(\w*)\s*\)\s*(noexcept)?\s*\{')


def bodies(text):
    for m in OPERATOR.finditer(text):
        start = m.end() - 1
        depth = 0
        i = start
        while True:
            c = text[i]
            if c == '{':
                depth += 1
            elif c == '}':
                depth -= 1
                if depth == 0:
                    break
            i += 1
        yield m, text[start:i + 1]


args = sys.argv[1:]
built = None
if args[:1] == ['--modmap']:
    built = set(re.findall(r'-fmodule-file="?([^=]+)=', pathlib.Path(args[1]).read_text()))
    args = args[2:]
for root in args:
    p = pathlib.Path(root)
    files = sorted(p.rglob('*.cppm')) if p.is_dir() else [p]
    total = {'destroy-first': 0, 'take-first': 0, 'other': 0}
    destroy_built = 0
    for f in files:
        text = f.read_text()
        name = re.search(r'^export module ([\w.]+);', text, re.M)
        in_build = built is not None and name is not None and name.group(1) in built
        for m, body in bodies(text):
            line = text.count('\n', 0, m.start()) + 1
            kind = 'copy' if m.group(2) else 'move'
            d = body.find('this->~')
            if d < 0:
                cls = 'other'
            else:
                r = body.find('_rusty_rhs')
                cls = 'take-first' if 0 <= r < d else 'destroy-first'
            total[cls] += 1
            if cls == 'destroy-first' and in_build:
                destroy_built += 1
            if cls != 'other':
                mark = ' [built]' if in_build else ''
                print(f"{cls:<13}  {f}:{line}  {m.group(1)} {kind}{mark}")
    extra = f" ({destroy_built} in modules the build compiles)" if built is not None else ''
    print(f"TOTAL {root}: destroy-first {total['destroy-first']}{extra}, "
          f"take-first {total['take-first']}, other {total['other']}")
