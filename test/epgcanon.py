#!/usr/bin/env python3
"""Canonical form of /epg.xml: the reference serves <programme> in random order (Go map
iteration), and consecutive <channel> elements with the same id (channels sharing a number)
in random order as well. Only these orders are normalised, nothing else.
Usage: epgcanon.py A B  -> exit 0 if canonically identical."""
import re, sys
PROG = re.compile(rb"\t<programme .*?</programme>\n", re.S)
CHAN = re.compile(rb"\t<channel id=\"([^\"]*)\">.*?</channel>\n", re.S)
def canon_channels(body):
    out, pos, run = [], 0, []
    def flush():
        out.extend(sorted(run)); run.clear()
    for m in CHAN.finditer(body):
        if m.start() != pos or (run and CHAN.match(run[-1]).group(1) != m.group(1)):
            flush()
            out.append(body[pos:m.start()])
        run.append(m.group(0)); pos = m.end()
    flush(); out.append(body[pos:])
    return b"".join(out)
def canon(body):
    progs = PROG.findall(body)
    return canon_channels(PROG.sub(b"", body)) + b"".join(sorted(progs))
if __name__ == "__main__":
    a = open(sys.argv[1], "rb").read(); b = open(sys.argv[2], "rb").read()
    print(f"epg bytes {len(a)}/{len(b)}, raw identical={a == b}, canonically identical={canon(a) == canon(b)}")
    sys.exit(0 if canon(a) == canon(b) else 1)
