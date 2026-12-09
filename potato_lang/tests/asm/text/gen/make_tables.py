# make_tables.py: turns sigma_ranges.txt (from probe_sigma.rs) into the two rodata range tables
# that rt_text.s uses. Usage: python3 make_tables.py sigma_ranges.txt
import sys
lines = open(sys.argv[1]).read().split("\n")
def read(tag):
    i = lines.index(tag.split()[0] + " " + tag.split()[1])
    n = int(lines[i].split()[1])
    return [tuple(int(x, 16) for x in lines[i + 1 + k].split()) for k in range(n)]
ign = read("IGN 0")  if False else None
def block(tag):
    idx = [k for k, l in enumerate(lines) if l.startswith(tag + " ")][0]
    n = int(lines[idx].split()[1])
    out = []
    for k in range(n):
        lo, hi = lines[idx + 1 + k].split()
        out.append((int(lo, 16), int(hi, 16)))
    return out
def emit(name, pairs, comment):
    out = []
    out.append("    .section .rodata.%s,\"a\",@progbits" % name)
    out.append("    .balign 8")
    out.append("%s:%s" % (name, "  # " + comment))
    out.append("    .quad %d" % len(pairs))
    flat = []
    for lo, hi in pairs:
        flat.append("0x%X, 0x%X" % (lo, hi))
    for k in range(0, len(flat), 4):
        out.append("    .long " + ", ".join(flat[k:k + 4]))
    return "\n".join(out)
ign = block("IGN")
cased = block("CASED")
print(emit("txt_ignorable_ranges", ign, "%d ranges of Case_Ignorable code points (lo, hi)" % len(ign)))
print()
print(emit("txt_cased_ranges", cased, "%d ranges of Cased code points that are not Case_Ignorable" % len(cased)))
