#!/usr/bin/env python3
"""Differential comparison of two telly instances: status, headers and body byte for byte.
Normalised: Date and Last-Modified (time stamps, request time in Go) are ignored, the random
multipart boundary is unified. --extended: additional edge cases.
Framing headers are compared semantically (IDENTf, see FRAMING).
/debug.json: the source keys removed in 2.1.0 (Favorites, FavoriteTag, CacheFiles) are removed from the
reference body before comparing (IDENT~); Content-Length then differs by design."""
import sys, json, http.client
REF = ("127.0.0.1", int(sys.argv[1])); NEW = ("127.0.0.1", int(sys.argv[2]))
CASES = [
    ("GET", "/discover.json", {}), ("GET", "/lineup_status.json", {}), ("GET", "/lineup.json", {}),
    ("GET", "/lineup.xml", {}), ("GET", "/device.xml", {}), ("GET", "/", {}), ("GET", "/epg.xml", {}),
    ("GET", "/debug.json", {}), ("GET", "/auto/v10000", {}), ("GET", "/auto/v42", {}),
    ("GET", "/auto/v99999", {}), ("GET", "/auto/vabc", {}),
    ("POST", "/lineup.post?scan=start", {}), ("POST", "/lineup.post?scan=abort", {}),
    ("POST", "/lineup.post?scan=foo", {}), ("POST", "/lineup.post", {}),
    ("GET", "/lineup.json", {}),  # again after the rescan
    ("GET", "/discover.json", {"Origin": "http://plex.example"}),
    ("OPTIONS", "/discover.json", {"Origin": "http://plex.example", "Access-Control-Request-Method": "GET"}),
    ("HEAD", "/discover.json", {}), ("GET", "/manage/", {}), ("GET", "/manage/index.html", {}),
    ("GET", "/doesnotexist", {}), ("GET", "/lineup.json/", {}),
]
EXTENDED = [
    ("GET", "/auto/v7", {}), ("GET", "/auto/v10001", {}), ("GET", "/auto/v10002", {}), ("GET", "/auto/v", {}),
    ("GET", "/auto/+10000", {}), ("GET", "/auto/v-0", {}), ("GET", "/auto/v%31", {}), ("GET", "/auto/", {}),
    ("GET", "/auto", {}), ("GET", "/auto/v1/", {}), ("GET", "/auto/v10000/x", {}), ("GET", "/auto/v10000?y=.xml", {}),
    ("POST", "/lineup.post/", {}), ("GET", "/epg.xml/", {}), ("GET", "/lineup.json/?q=1", {}), ("GET", "//", {}),
    ("GET", "/discover.json//", {}), ("GET", "/LINEUP.JSON", {}), ("GET", "//lineup.json", {}),
    ("POST", "/doesnotexist", {}), ("POST", "/discover.json", {}), ("PUT", "/lineup.json", {}),
    ("GET", "/lineup.xml?x=1", {}), ("GET", "/lineup.json?a.xml", {}), ("GET", "/metrics/", {}),
    ("GET", "/manage", {}), ("HEAD", "/manage/", {}), ("GET", "/manage/favicon.ico", {}),
    ("GET", "/manage/styles.css", {}), ("GET", "/manage/main.js", {}), ("GET", "/manage/polyfills.js", {}),
    ("GET", "/manage/runtime.js", {}), ("GET", "/manage/3rdpartylicenses.txt", {}),
    ("GET", "/manage/assets/logo.svg", {}), ("GET", "/manage/assets", {}), ("GET", "/manage/assets/", {}),
    ("GET", "/manage/assets/x/", {}), ("GET", "/manage/nope", {}), ("GET", "/manage/x/", {}),
    ("GET", "/manage//index.html", {}), ("GET", "/manage/../main.go", {}), ("GET", "/manage/%2e%2e/x", {}),
    ("GET", "/manage/index.html/", {}), ("GET", "/manage/main.js", {"Range": "bytes=0-9"}),
    ("GET", "/manage/main.js", {"Range": "bytes=-5"}), ("GET", "/manage/main.js", {"Range": "bytes=999999-"}),
    ("GET", "/manage/main.js", {"Range": "bytes=abc"}), ("GET", "/manage/main.js", {"Range": "bytes=0-1,5-6"}),
    ("GET", "/manage/main.js", {"If-Modified-Since": "Mon, 01 Jan 2035 00:00:00 GMT"}),
    ("GET", "/manage/main.js", {"If-Modified-Since": "Mon, 01 Jan 2001 00:00:00 GMT"}),
    ("GET", "/manage/main.js", {"If-None-Match": "*"}), ("GET", "/manage/main.js", {"If-Match": "\"x\""}),
    ("HEAD", "/manage/main.js", {}), ("HEAD", "/manage", {}), ("HEAD", "/doesnotexist", {"Origin": "http://x"}),
    ("OPTIONS", "/nope", {"Origin": "http://x"}), ("OPTIONS", "/discover.json", {}),
    ("GET", "/debug.json/", {}), ("GET", "/lineup.json", {"Connection": "close"}),
    ("GET", "/doesnotexist", {"Origin": "http://x"}), ("GET", "/epg.xml", {"Origin": "http://x"}),
]
if len(sys.argv) > 3 and sys.argv[3] == "--extended":
    CASES = CASES + EXTENDED
IGNORE_HDR = {"date", "last-modified"}
# Framing (2.1.0, hyper, ADR-11): Content-Length vs. chunked may differ; the body is compared byte for
# byte, and a Content-Length the reference sends must be sent with the same value.
FRAMING = {"content-length", "transfer-encoding"}
def same_framing(a, b):
    ca = dict(a[1]).get("content-length"); cb = dict(b[1]).get("content-length")
    strip = lambda r: (r[0], [h for h in r[1] if h[0] not in FRAMING], r[2])
    return (ca is None or ca == cb) and strip(a) == strip(b)
import re
def norm_body(b):
    # multipart/byteranges: unify the random boundary (random in Go as well)
    return re.sub(rb"[0-9a-f]{60}", b"<BOUNDARY>", b)
from epgcanon import canon as canon_epg
def fetch(host, m, p, h):
    c = http.client.HTTPConnection(*host, timeout=10); c.request(m, p, headers=h); r = c.getresponse()
    body = norm_body(r.read()); hdr = sorted((k.lower(), norm_body(v.encode()).decode()) for k, v in r.getheaders() if k.lower() not in IGNORE_HDR)
    return r.status, hdr, body
failed = 0; out = []
for m, p, h in CASES:
    a = fetch(REF, m, p, h); b = fetch(NEW, m, p, h)
    same = a == b
    tag = "IDENT" if same else "DIFF "
    if not same and same_framing(a, b):
        same = True; tag = "IDENTf"
    if not same and p.startswith("/debug.json") and a[0] == b[0]:
        stripped = re.sub(rb',"CacheFiles":(true|false)', b"", re.sub(rb',"Favorites":(null|\[[^\]]*\]),"FavoriteTag":"(?:[^"\\]|\\.)*"', b"", a[2]))
        cl = lambda hdr, n: [(k, str(n) if k == "content-length" else v) for k, v in hdr]
        if stripped == b[2] and b"Favorite" not in b[2] and b"CacheFiles" not in b[2] and cl(a[1], len(stripped)) == b[1]:
            same = True; tag = "IDENT~"
    if not same and p == "/epg.xml" and len(a[2]) == len(b[2]) and canon_epg(a[2]) == canon_epg(b[2]) and (
            a[:2] == b[:2] or same_framing((a[0], a[1], b""), (b[0], b[1], b""))):
        same = True; tag = "IDENT*"
    out.append(f"{tag:6} {m:7} {p:32} status={a[0]}/{b[0]} bytes={len(a[2])}/{len(b[2])}")
    if not same:
        failed += 1
        if a[0] != b[0]: out.append(f"    status: ref={a[0]} new={b[0]}")
        if a[1] != b[1]:
            out.append(f"    header ref: {a[1]}"); out.append(f"    header new: {b[1]}")
        if a[2] != b[2]:
            out.append(f"    body ref: {a[2][:300]!r}"); out.append(f"    body new: {b[2][:300]!r}")
print("\n".join(out)); print("IDENT* = identical after normalising the order of <programme> elements and of <channel> elements sharing an id (random in the reference already)")
print("IDENTf = identical except framing (Content-Length instead of chunked, hyper since 2.1.0)")
print("IDENT~ = /debug.json identical without the source keys removed in 2.1.0")
print(f"cases: {len(CASES)}, identical: {len(CASES)-failed}, different: {failed}")
sys.exit(1 if failed else 0)
