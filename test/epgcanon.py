#!/usr/bin/env python3
"""Kanonische Form von /epg.xml: die Referenz liefert <programme> in zufaelliger Reihenfolge
(Go-Map-Iteration). Normalisiert wird nur die Reihenfolge, sonst nichts.
Aufruf: epgcanon.py A B  -> Exit 0 wenn kanonisch identisch."""
import re, sys
PROG = re.compile(rb"\t<programme .*?</programme>\n", re.S)
def canon(body):
    progs = PROG.findall(body)
    return PROG.sub(b"", body) + b"".join(sorted(progs))
if __name__ == "__main__":
    a = open(sys.argv[1], "rb").read(); b = open(sys.argv[2], "rb").read()
    print(f"epg bytes {len(a)}/{len(b)}, roh identisch={a == b}, kanonisch identisch={canon(a) == canon(b)}")
    sys.exit(0 if canon(a) == canon(b) else 1)
