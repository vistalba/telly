#!/usr/bin/env python3
"""Canonical form of /epg.xml: the reference serves <programme> in random order (Go map
iteration). Only the order is normalised, nothing else.
Usage: epgcanon.py A B  -> exit 0 if canonically identical."""
import re, sys
PROG = re.compile(rb"\t<programme .*?</programme>\n", re.S)
def canon(body):
    progs = PROG.findall(body)
    return PROG.sub(b"", body) + b"".join(sorted(progs))
if __name__ == "__main__":
    a = open(sys.argv[1], "rb").read(); b = open(sys.argv[2], "rb").read()
    print(f"epg bytes {len(a)}/{len(b)}, raw identical={a == b}, canonically identical={canon(a) == canon(b)}")
    sys.exit(0 if canon(a) == canon(b) else 1)
