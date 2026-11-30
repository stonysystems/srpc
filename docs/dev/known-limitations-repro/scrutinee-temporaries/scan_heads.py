# K162's survey: find the if-let, while-let, match, let-else and for heads of Rust
# sources and report those whose scrutinee text contains a guard-producing call.
# Textual, read-only, standard library only. Comments and string and char literals are
# masked first (offsets and newlines kept); a head inside a #[cfg(test)] or #[test]
# item is marked "test". Usage: scan_heads.py FILE...
# Prints one TSV row per guard-producing head (file, line, kind, prod|test, head text,
# whitespace collapsed), then one summary line starting with "# heads:".
import re
import sys

GUARD = re.compile(
    r"\.(lock|try_lock|borrow|borrow_mut|try_borrow|try_borrow_mut|read|write|get_reply)\s*\("
    # get_reply is rpc/client.rs's accessor that returns a MutexGuard;
    # a bare lock(&m) is the free function in Lion's join_handle.rs
    r"|(?<![\w.])lock\s*\("
)
KINDS = ("if let", "while let", "match", "let-else", "for")


def blank(out, i, j):
    for k in range(i, j):
        if out[k] != "\n":
            out[k] = " "


def mask(src):
    out = list(src)
    i, n = 0, len(src)
    while i < n:
        c = src[i]
        if src.startswith("//", i):
            j = src.find("\n", i)
            j = n if j < 0 else j
            blank(out, i, j)
            i = j
        elif src.startswith("/*", i):
            depth, j = 1, i + 2
            while j < n and depth:
                if src.startswith("/*", j):
                    depth += 1
                    j += 2
                elif src.startswith("*/", j):
                    depth -= 1
                    j += 2
                else:
                    j += 1
            blank(out, i, j)
            i = j
        elif c == "r" and re.match(r'r#*"', src[i:i + 10]) and \
                (i == 0 or not (src[i - 1].isalnum() or src[i - 1] == "_")):
            m = re.match(r'r(#*)"', src[i:])
            end = src.find('"' + m.group(1), i + len(m.group(0)))
            end = n if end < 0 else end + 1 + len(m.group(1))
            blank(out, i + 1, end)
            i = end
        elif c == '"':
            j = i + 1
            while j < n and src[j] != '"':
                j += 2 if src[j] == "\\" else 1
            blank(out, i + 1, j)
            i = j + 1
        elif c == "'":
            m = re.match(r"'(\\.|\\x[0-9a-fA-F]{2}|\\u\{[0-9a-fA-F]+\}|[^\\'])'", src[i:])
            if m:
                blank(out, i + 1, i + len(m.group(0)) - 1)
                i += len(m.group(0))
            else:
                i += 1  # a lifetime
        else:
            i += 1
    return "".join(out)


def block_end(s, open_idx):
    depth = 0
    for j in range(open_idx, len(s)):
        if s[j] == "{":
            depth += 1
        elif s[j] == "}":
            depth -= 1
            if depth == 0:
                return j
    return len(s)


def test_regions(s):
    regs = []
    for m in re.finditer(r"#\[\s*(cfg\s*\(\s*test\s*\)|test)\s*\]", s):
        j = s.find("{", m.end())
        semi = s.find(";", m.end())
        if j < 0 or 0 <= semi < j:  # `#[cfg(test)] mod x;` or `use ...;`: no inline body
            continue
        regs.append((m.start(), block_end(s, j)))
    return regs


def head_end(s, start):
    # Index of the '{' that opens the body, at paren and bracket depth 0; a closure or
    # block inside parentheses is skipped.
    depth = 0
    j = start
    while j < len(s):
        c = s[j]
        if c in "([":
            depth += 1
        elif c in ")]":
            depth -= 1
        elif c == "{":
            if depth == 0:
                return j
            j = block_end(s, j)
        j += 1
    return len(s)


def let_else(s, start):
    # For a `let` at start: the index of its `else`, or None when it has none.
    depth = 0
    j = start
    while j < len(s):
        c = s[j]
        if c == "{":
            j = block_end(s, j) + 1
            continue
        if c in "([":
            depth += 1
        elif c in ")]":
            depth -= 1
        elif c == ";" and depth == 0:
            return None
        elif depth == 0 and s.startswith("else", j) and not (s[j - 1].isalnum() or s[j - 1] == "_") \
                and not (s[j + 4:j + 5].isalnum() or s[j + 4:j + 5] == "_"):
            k = j - 1
            while k > start and s[k].isspace():
                k -= 1
            if s[k] != "}":
                return j
        j += 1
    return None


def scan(path):
    # Returns (line, kind, in_test, head text, has_guard) for every head in the file.
    s = mask(open(path, encoding="utf-8").read())
    regs = test_regions(s)
    rows = []
    for m in re.finditer(r"\b(if\s+let|while\s+let|match|for|let)\b", s):
        kw = re.sub(r"\s+", " ", m.group(1))
        if kw in ("if let", "while let", "match"):
            head = s[m.end():head_end(s, m.end())]
        elif kw == "for":
            # for PAT in EXPR {, skipping for<'a> bounds and `impl X for Y`
            if re.match(r"\s*<", s[m.end():]):
                continue
            if re.search(r"\bimpl\b[^;{}]*$", s[max(0, m.start() - 200):m.start()]):
                continue
            mi = re.compile(r"\bin\b").search(s, m.end())
            if not mi:
                continue
            head = s[mi.end():head_end(s, mi.end())]
        else:  # a plain let counts only when it has an else
            if re.search(r"(if|while)\s+$", s[max(0, m.start() - 10):m.start()]):
                continue
            el = let_else(s, m.end())
            if el is None:
                continue
            head, kw = s[m.end():el], "let-else"
        in_test = any(a <= m.start() <= b for a, b in regs)
        rows.append((s.count("\n", 0, m.start()) + 1, kw, in_test,
                     re.sub(r"\s+", " ", head).strip(), bool(GUARD.search(head))))
    return rows


def main(paths):
    prod = {k: 0 for k in KINDS}
    guards = 0
    for p in paths:
        for line, kind, in_test, head, has_guard in scan(p):
            if not in_test:
                prod[kind] += 1
            if has_guard:
                guards += not in_test
                print("\t".join((p, str(line), kind, "test" if in_test else "prod", head)))
    total = sum(prod.values())
    kinds = ", ".join(f"{k} {prod[k]}" for k in KINDS)
    print(f"# heads: {total} outside test code ({kinds}); {guards} of them with a guard-producing call")


if __name__ == "__main__":
    main(sys.argv[1:])
