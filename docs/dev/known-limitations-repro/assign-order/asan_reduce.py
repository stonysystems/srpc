# K161: reduce one AddressSanitizer report to what the entry claims, and judge it.
# Prints the first error line, the access line, the freed region, and from the access
# stack and the "freed by" stack: frame #0, every frame that names an operator= or a
# destructor, and the frame that called the outermost operator=. Addresses, pids and
# module offsets are dropped, template argument lists are shortened to <...>, libc++
# ABI tags are removed and libc++'s and ASan's source directories are abbreviated.
# The verdict (last line, exit 0) is "expected" only when the report is a
# heap-use-after-free and a frame matching <operator regex> is in both stacks.
# Usage: asan_reduce.py <stderr file> <exit status> <scenario> <label> <operator regex>
import re
import sys

path, status, scenario, label, op_re = sys.argv[1:6]
lines = open(path, errors='replace').read().splitlines()
FRAME = re.compile(r'\s*#(\d+) 0x[0-9a-f]+ in (.*)$')


def shorten(fn):
    fn = fn.replace('operator->', 'operator\x01')
    fn = re.sub(r'\[abi:\w+\]', '', fn)
    while True:
        new = re.sub(r'<[^<>]*>', '\x02', fn)
        if new == fn:
            break
        fn = new
    return fn.replace('\x02', '<...>').replace('\x01', '->')


def frame(line):
    m = FRAME.match(line)
    if not m:
        return None
    rest, loc = m.group(2), ''
    lm = re.search(r' (\S+:\d+(?::\d+)?)$', rest) or re.search(r' \((\S+)\+0x[0-9a-f]+\)$', rest)
    if lm:
        rest, loc = rest[:lm.start()], lm.group(1)
    loc = re.sub(r'\S*/include/c\+\+/v1/', '<libc++>/', loc)
    loc = re.sub(r'\S*compiler-rt/lib/asan/', '<asan>/', loc)
    return int(m.group(1)), shorten(rest), loc


def stack(start):
    out = []
    for line in lines[start:]:
        f = frame(line)
        if f is None:
            if out:
                break
            continue
        out.append(f)
    return out


def keep(frames):
    ops = [i for i, f in enumerate(frames) if 'operator=' in f[1]]
    last = ops[-1] + 1 if ops else 0
    return [f for i, f in enumerate(frames)
            if i == 0 or i in ops or '::~' in f[1] or (ops and i == last)]


def scrub(s):
    s = re.sub(r'^==\d+==', '', s)
    s = re.sub(r' at pc 0x[0-9a-f]+ bp 0x[0-9a-f]+ sp 0x[0-9a-f]+', '', s)
    return re.sub(r'0x[0-9a-f]+', '<addr>', s)


err = next((i for i, s in enumerate(lines) if 'ERROR: AddressSanitizer' in s), None)
if err is None:
    out = [s for s in lines if s.strip()][:3]
    for s in out:
        print('  ' + scrub(s))
    print(f"{scenario}: FAIL: no AddressSanitizer report (exit {status}), expected a "
          f"heap-use-after-free in {label}")
    sys.exit(1)
print('  ' + scrub(lines[err]))
access = stack(err + 1)
free_at = next((i for i, s in enumerate(lines) if s.startswith('freed by thread')), None)
freed = stack(free_at + 1) if free_at is not None else []
for s in lines[err + 1:]:
    if re.match(r'(READ|WRITE) of size', s) or 'is located' in s:
        print('  ' + scrub(s))
for f in keep(access):
    print(f"  access #{f[0]} {f[1]} {f[2]}".rstrip())
if free_at is not None:
    print('  ' + lines[free_at].rstrip(':'))
    for f in keep(freed):
        print(f"  freed  #{f[0]} {f[1]} {f[2]}".rstrip())
kind = re.search(r'AddressSanitizer: ([\w-]+)', lines[err]).group(1)
in_access = any(re.search(op_re, f[1]) for f in access)
in_freed = any(re.search(op_re, f[1]) for f in freed)
if kind == 'heap-use-after-free' and in_access and in_freed:
    print(f"{scenario}: heap-use-after-free in {label} (expected)")
    sys.exit(0)
where = []
if not in_access:
    where.append('not in the access stack')
if not in_freed:
    where.append('not in the freed-by stack')
print(f"{scenario}: FAIL: {kind}; expected a heap-use-after-free in {label}"
      + (f" ({label} {', '.join(where)})" if where else ''))
sys.exit(1)
