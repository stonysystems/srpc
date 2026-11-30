#!/usr/bin/env python3
# classify.py <outdir> : per case, which serialize path the object file instantiated/referenced.
# $NM names llvm-nm (run.sh passes the one next to the build's clang++).
import os, re, subprocess, sys
NM = os.environ.get("NM", "llvm-nm")
out = sys.argv[1]
cases = sorted(f[:-2] for f in os.listdir(out) if f.endswith(".o")) + sorted(
    f[:-4] for f in os.listdir(out) if f.endswith(".err") and not os.path.exists(os.path.join(out, f[:-4] + ".o")) and os.path.getsize(os.path.join(out, f)) > 0)
def short(s):
    s = s.replace("@srpc.serializable", "").replace("std::__1::basic_string<char, std::__1::char_traits<char>, std::__1::allocator<char>>", "std::string")
    s = s.replace("std::__1::basic_string_view<char, std::__1::char_traits<char>>", "std::string_view").replace("srpc::BinaryWriteArchive", "WA")
    return s
for c in cases:
    o = os.path.join(out, c + ".o")
    if not os.path.exists(o):
        err = open(os.path.join(out, c + ".err")).read()
        m = re.search(r"error: (.*)", err)
        print(f"{c:18} COMPILE-ERROR: {m.group(1)[:150] if m else '?'}")
        continue
    syms = subprocess.run([NM, "-C", o], capture_output=True, text=True).stdout.splitlines()
    syms = [short(l.split(None, 1)[1] if l.startswith(" ") else l.split(None, 2)[2]) for l in syms if l.strip()]
    tags = []
    for s in syms:
        if "unsigned char" in s and "app::" not in s:  # the user overload's own uint8_t write
            continue
        if re.search(r"decltype\(serialize\(srpc::Serialize_::impl_::tag\{\}.*\) srpc::Serialize_::serialize<([^>]*?), WA&>", s):
            tags.append("DISPATCHER<S=" + re.search(r"srpc::Serialize_::serialize<(.*?), WA&>", s).group(1) + ">")
        elif re.match(r"void srpc::Serialize_::serialize<", s):
            tags.append("GENERIC<" + re.search(r"serialize<(.*?)>\(", s).group(1) + ">")
        elif "adl_serialize_bridge<" in s:
            tags.append("BRIDGE")
        elif re.match(r"srpc::Serialize_::impl_::serialize\(srpc::Serialize_::impl_::tag, ", s):
            tags.append("LANE(" + re.search(r"tag, (.*?), WA&\)", s).group(1) + ")")
        elif re.match(r"srpc::Serialize_::serialize\((.*?), WA&\)", s):
            tags.append("NONTEMPLATE(" + re.match(r"srpc::Serialize_::serialize\((.*?), WA&\)", s).group(1) + ")")
        elif "srpc_adl_serialize<" in s:
            tags.append("ADL-FALLBACK")
        elif re.match(r"app::serialize\(", s):
            tags.append("USER-OVERLOAD")
        elif re.match(r"void srpc::serialize<", s) or re.match(r"srpc::serialize\(", s):
            tags.append("SUPPORT:" + s[:60])
    run = os.path.join(out, c + ".run")
    rb = open(run).read().strip().replace("\n", " ") if os.path.exists(run) else "(not run)"
    print(f"{c:18} {rb:46} {' '.join(dict.fromkeys(tags))}")
