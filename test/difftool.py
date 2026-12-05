#!/usr/bin/env python3
"""Differential-Vergleich zweier Telly-Instanzen. Vergleicht Status, Header (ohne Date) und Body byte-genau.
Normalisierung: nur Date-Header (Zeitstempel)."""
import sys, json, http.client
REF = ("127.0.0.1", int(sys.argv[1])); NEW = ("127.0.0.1", int(sys.argv[2]))
CASES = [
    ("GET", "/discover.json", {}), ("GET", "/lineup_status.json", {}), ("GET", "/lineup.json", {}),
    ("GET", "/lineup.xml", {}), ("GET", "/device.xml", {}), ("GET", "/", {}), ("GET", "/epg.xml", {}),
    ("GET", "/debug.json", {}), ("GET", "/auto/v10000", {}), ("GET", "/auto/v42", {}),
    ("GET", "/auto/v99999", {}), ("GET", "/auto/vabc", {}),
    ("POST", "/lineup.post?scan=start", {}), ("POST", "/lineup.post?scan=abort", {}),
    ("POST", "/lineup.post?scan=foo", {}), ("POST", "/lineup.post", {}),
    ("GET", "/lineup.json", {}),  # nach Rescan nochmals
    ("GET", "/discover.json", {"Origin": "http://plex.example"}),
    ("OPTIONS", "/discover.json", {"Origin": "http://plex.example", "Access-Control-Request-Method": "GET"}),
    ("HEAD", "/discover.json", {}), ("GET", "/manage/", {}), ("GET", "/manage/index.html", {}),
    ("GET", "/doesnotexist", {}), ("GET", "/lineup.json/", {}),
]
IGNORE_HDR = {"date"}
from epgcanon import canon as canon_epg
def fetch(host, m, p, h):
    c = http.client.HTTPConnection(*host, timeout=10); c.request(m, p, headers=h); r = c.getresponse()
    body = r.read(); hdr = sorted((k.lower(), v) for k, v in r.getheaders() if k.lower() not in IGNORE_HDR)
    return r.status, hdr, body
failed = 0; out = []
for m, p, h in CASES:
    a = fetch(REF, m, p, h); b = fetch(NEW, m, p, h)
    same = a == b
    tag = "IDENT" if same else "DIFF "
    if not same and p == "/epg.xml" and a[:2] == b[:2] and len(a[2]) == len(b[2]) and canon_epg(a[2]) == canon_epg(b[2]):
        same = True; tag = "IDENT*"
    out.append(f"{tag:6} {m:7} {p:32} status={a[0]}/{b[0]} bytes={len(a[2])}/{len(b[2])}")
    if not same:
        failed += 1
        if a[0] != b[0]: out.append(f"    status: ref={a[0]} new={b[0]}")
        if a[1] != b[1]:
            out.append(f"    header ref: {a[1]}"); out.append(f"    header new: {b[1]}")
        if a[2] != b[2]:
            out.append(f"    body ref: {a[2][:300]!r}"); out.append(f"    body new: {b[2][:300]!r}")
print("\n".join(out)); print("IDENT* = identisch nach Sortierung der <programme>-Elemente (Reihenfolge ist schon in der Referenz zufaellig)")
print(f"Faelle: {len(CASES)}, identisch: {len(CASES)-failed}, abweichend: {failed}")
sys.exit(1 if failed else 0)
