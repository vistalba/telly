#!/usr/bin/env python3
"""Send Plex requests on TCP level to the reference and the new image and compare the raw response bytes.

Requests as Plex Media Server sends them (libcurl, User-Agent PlexMediaServer/<version>, paths from the
Plex binary: /discover.json, /lineup.json, /lineup_status.json, /lineup.post?scan=start&source=..,
/lineup.post?scan=abort, /device.xml, stream URL from the lineup).
Only the value of the Date header is masked. Byte-identical responses are reported as IDENT.
Since 2.1.0 (hyper, ADR-11) the comparison is semantic: per response the status line, the set of headers
(without Date and framing; a Content-Length of the reference must have the same value) and the body
without chunk framing must be equal (SAME). Header order and case, and Content-Length instead of chunked
may differ. proto mode (protocol errors): the status codes must be equal (SAME); for 2xx also headers
and body. Error texts and connection handling of malformed requests come from hyper (ERRTXT, reported);
known parser differences are listed in KNOWN.

Usage: plexwire.py <ref host:port> <new host:port> <mode: api|proto|stream> [--out DIR]
"""
import re
import socket
import sys
import time

UA = b"PlexMediaServer/1.43.6.11212-fa660d0cd"
HOST = b"192.0.2.10:6077"  # like Base-Address, the way Plex addresses the device


def req(method, path, version=b"HTTP/1.1", extra=(), host=HOST, ua=UA, body=None):
    h = [method + b" " + path + b" " + version, b"Host: " + host]
    if ua:
        h.append(b"User-Agent: " + ua)
    h.append(b"Accept: */*")
    h += list(extra)
    if body is not None:
        h.append(b"Content-Length: " + str(len(body)).encode())
    return b"\r\n".join(h) + b"\r\n\r\n" + (body or b"")


CLOSE = (b"Connection: close",)
PLEXHDR = (b"Accept-Encoding: gzip", b"X-Plex-Client-Identifier: test-ident",
           b"X-Plex-Product: Plex Media Server", b"X-Plex-Version: 1.43.6.11212-fa660d0cd")

API_PATHS = [
    (b"GET", b"/discover.json"),
    (b"GET", b"/lineup_status.json"),
    (b"GET", b"/lineup.json"),
    (b"GET", b"/device.xml"),
    (b"GET", b"/epg.xml"),
    (b"POST", b"/lineup.post?scan=start&source=Cable"),
    (b"POST", b"/lineup.post?scan=start&source=Antenna"),
    (b"POST", b"/lineup.post?scan=abort"),
    (b"GET", b"/lineup.post?scan=start&source=Cable"),
    (b"GET", b"/lineup_status.json"),
    (b"GET", b"/auto/v10000"),
    (b"GET", b"/auto/v10005"),
    (b"GET", b"/auto/v99999"),
    (b"GET", b"/discover.json/"),
    (b"GET", b"/lineup.json?show=found"),
]


def api_cases():
    cases = []
    for m, p in API_PATHS:
        body = b"" if m == b"POST" else None
        cases.append((f"{m.decode()} {p.decode()} curl/1.1 close", [req(m, p, extra=CLOSE, body=body)]))
        cases.append((f"{m.decode()} {p.decode()} curl/1.1 plex-header close",
                      [req(m, p, extra=PLEXHDR + CLOSE, body=body)]))
        cases.append((f"{m.decode()} {p.decode()} HTTP/1.0", [req(m, p, version=b"HTTP/1.0", body=body)]))
        if m == b"GET":
            cases.append((f"HEAD {p.decode()} close", [req(b"HEAD", p, extra=CLOSE)]))
    # libcurl connection reuse: Plex asks one after the other over one keep-alive connection
    seq = [req(b"GET", b"/discover.json"), req(b"GET", b"/lineup_status.json"),
           req(b"GET", b"/lineup.json"), req(b"POST", b"/lineup.post?scan=start&source=Cable", body=b""),
           req(b"GET", b"/lineup_status.json"), req(b"GET", b"/device.xml", extra=CLOSE)]
    cases.append(("keep-alive sequence (6 requests, one connection)", [b"".join(seq[:1])] + seq[1:]))
    cases.append(("pipelining (6 requests in one packet)", [b"".join(seq)]))
    cases.append(("Host as name", [req(b"GET", b"/discover.json", host=b"telly:6077", extra=CLOSE)]))
    cases.append(("without User-Agent", [req(b"GET", b"/lineup.json", ua=None, extra=CLOSE)]))
    cases.append(("Keep-Alive explicit", [req(b"GET", b"/discover.json", extra=(b"Connection: keep-alive",)),
                                          req(b"GET", b"/lineup.json", extra=CLOSE)]))
    return cases


def proto_cases():
    """HTTP edge cases (Go net/http behaviour)."""
    big = b"X-Big: " + b"a" * (1 << 20) + b"\r\n"
    raw = [
        ("HTTP/1.0 keep-alive", [req(b"GET", b"/discover.json", version=b"HTTP/1.0", extra=(b"Connection: keep-alive",)),
                                 req(b"GET", b"/lineup.json", version=b"HTTP/1.0")]),
        ("HTTP/1.0 keep-alive large", [req(b"GET", b"/lineup.json", version=b"HTTP/1.0", extra=(b"Connection: keep-alive",))]),
        ("without Host HTTP/1.1", [b"GET /discover.json HTTP/1.1\r\nUser-Agent: x\r\n\r\n"]),
        ("without Host HTTP/1.0", [b"GET /discover.json HTTP/1.0\r\n\r\n"]),
        ("two Host", [b"GET /discover.json HTTP/1.1\r\nHost: a\r\nHost: b\r\n\r\n"]),
        ("Host invalid", [b"GET /discover.json HTTP/1.1\r\nHost: a b\r\nConnection: close\r\n\r\n"]),
        ("request line broken", [b"GET /discover.json\r\nHost: a\r\n\r\n"]),
        ("method invalid", [b"G(T /discover.json HTTP/1.1\r\nHost: a\r\n\r\n"]),
        ("version invalid", [b"GET /discover.json HTTP/x\r\nHost: a\r\n\r\n"]),
        ("HTTP/2.0", [b"GET /discover.json HTTP/2.0\r\nHost: a\r\n\r\n"]),
        ("HTTP/1.2", [b"GET /discover.json HTTP/1.2\r\nHost: a\r\nConnection: close\r\n\r\n"]),
        ("header without colon", [b"GET /discover.json HTTP/1.1\r\nHost: a\r\nBroken\r\n\r\n"]),
        ("header name invalid", [b"GET /discover.json HTTP/1.1\r\nHost: a\r\nX Y: 1\r\n\r\n"]),
        ("header value control character", [b"GET /discover.json HTTP/1.1\r\nHost: a\r\nX-A: a\x01b\r\n\r\n"]),
        ("header continuation line", [b"GET /discover.json HTTP/1.1\r\nHost: a\r\nX-A: a\r\n b\r\nConnection: close\r\n\r\n"]),
        ("first header line with leading space", [b"GET /discover.json HTTP/1.1\r\n Host: a\r\n\r\n"]),
        ("LF only", [b"GET /discover.json HTTP/1.1\nHost: a\nConnection: close\n\n"]),
        ("empty line before request", [b"\r\nGET /discover.json HTTP/1.1\r\nHost: a\r\n\r\n"]),
        ("absolute URL", [b"GET http://x.example:6077/discover.json HTTP/1.1\r\nHost: a\r\nConnection: close\r\n\r\n"]),
        ("URL invalid", [b"GET discover.json HTTP/1.1\r\nHost: a\r\n\r\n"]),
        ("URL escape invalid", [b"GET /disc%zzover.json HTTP/1.1\r\nHost: a\r\n\r\n"]),
        ("URL escape valid", [b"GET /discover%2Ejson HTTP/1.1\r\nHost: a\r\nConnection: close\r\n\r\n"]),
        ("Expect 100-continue with body", [b"POST /lineup.post?scan=abort HTTP/1.1\r\nHost: a\r\nExpect: 100-continue\r\nContent-Length: 5\r\n\r\n"]),
        ("Expect unknown", [b"GET /discover.json HTTP/1.1\r\nHost: a\r\nExpect: foo\r\n\r\n"]),
        ("POST with body, keep-alive", [b"POST /lineup.post?scan=abort HTTP/1.1\r\nHost: a\r\nContent-Length: 5\r\n\r\nhello",
                                       req(b"GET", b"/lineup_status.json", extra=CLOSE)]),
        ("POST chunked body", [b"POST /lineup.post?scan=abort HTTP/1.1\r\nHost: a\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nhello\r\n0\r\n\r\n",
                               req(b"GET", b"/lineup_status.json", extra=CLOSE)]),
        ("POST chunked broken", [b"POST /lineup.post?scan=abort HTTP/1.1\r\nHost: a\r\nTransfer-Encoding: chunked\r\n\r\nzz\r\n"]),
        ("POST body large", [b"POST /lineup.post?scan=abort HTTP/1.1\r\nHost: a\r\nContent-Length: 300000\r\n\r\n" + b"x" * 300000]),
        ("Transfer-Encoding gzip", [b"POST /lineup.post?scan=abort HTTP/1.1\r\nHost: a\r\nTransfer-Encoding: gzip\r\n\r\n"]),
        ("Content-Length twice, different", [b"POST /lineup.post?scan=abort HTTP/1.1\r\nHost: a\r\nContent-Length: 1\r\nContent-Length: 2\r\n\r\nxx"]),
        ("Content-Length invalid", [b"POST /lineup.post?scan=abort HTTP/1.1\r\nHost: a\r\nContent-Length: -1\r\n\r\n"]),
        ("header too large", [b"GET /discover.json HTTP/1.1\r\nHost: a\r\n" + big + b"\r\n"]),
        ("OPTIONS with Origin", [req(b"OPTIONS", b"/lineup.json", extra=(b"Origin: http://plex", ) + CLOSE)]),
        ("GET with Origin", [req(b"GET", b"/discover.json", extra=(b"Origin: http://plex", ) + CLOSE)]),
        ("Pragma no-cache", [req(b"GET", b"/discover.json", extra=(b"Pragma: no-cache", ) + CLOSE)]),
        ("unknown method", [req(b"PUT", b"/discover.json", extra=CLOSE, body=b"")]),
        ("HEAD root", [req(b"HEAD", b"/", extra=CLOSE)]),
        ("path with fragment", [b"GET /discover.json#x HTTP/1.1\r\nHost: a\r\nConnection: close\r\n\r\n"]),
    ]
    return raw


# Known differences of hyper's HTTP/1 parser (2.1.0, ADR-11): only malformed or unusual requests that
# libcurl (Plex) does not send. Reported as KNOWN; the observed reason must match exactly.
KNOWN = {
    "HTTP/1.0 keep-alive large": ("response 0: headers", "hyper confirms HTTP/1.0 keep-alive with a Connection header"),
    "HTTP/2.0": ("response 0: status b'HTTP/1.1 505", "hyper: 400 instead of 505 for an HTTP/2.0 request line"),
    "HTTP/1.2": ("response 0: status b'HTTP/1.1 200 OK' vs b'HTTP/1.1 400", "hyper rejects HTTP/1.2, Go treats it as 1.1"),
    "header continuation line": ("response 0: status b'HTTP/1.1 200 OK' vs b'HTTP/1.1 400", "hyper rejects obsolete line folding (RFC 9112 allows it)"),
    "empty line before request": ("response 0: status b'HTTP/1.1 400 Bad Request' vs b'HTTP/1.1 200 OK'", "hyper skips a leading empty line (RFC 9112 recommends it)"),
    "POST chunked broken": ("response 0: headers [(b'connection', [b'close'])] vs []", "connection is closed without the Connection header"),
    "Transfer-Encoding gzip": ("response 0: status b'HTTP/1.1 501", "hyper: 400 instead of 501 for an unknown transfer coding"),
    "path with fragment": ("response 0: status b'HTTP/1.1 404 Not Found' vs b'HTTP/1.1 200 OK'", "hyper drops the #fragment of the request target"),
}


def talk(addr, parts, limit=None, wait=8.0):
    host, port = addr.rsplit(":", 1)
    s = socket.create_connection((host, int(port)), timeout=wait)
    out = b""
    try:
        for i, p in enumerate(parts):
            s.sendall(p)
            if i < len(parts) - 1:  # wait for the response like libcurl on reuse
                time.sleep(0.4)
        s.settimeout(wait)
        while True:
            try:
                d = s.recv(65536)
            except socket.timeout:
                break
            if not d:
                break
            out += d
            if limit and len(out) >= limit:
                break
    finally:
        s.close()
    return out


DATE = re.compile(rb"\r\nDate: [A-Za-z]{3}, \d\d [A-Za-z]{3} \d{4} \d\d:\d\d:\d\d GMT")


def mask(b):
    return DATE.sub(b"\r\nDate: <DATE>", b)


def dechunk(b):
    head, _, rest = b.partition(b"\r\n\r\n")
    if b"Transfer-Encoding: chunked" not in head:
        return head, rest, []
    body, sizes = b"", []
    while rest:
        line, sep, rest = rest.partition(b"\r\n")
        if not sep:
            break
        try:
            n = int(line.split(b";")[0], 16)
        except ValueError:
            break
        sizes.append(n)
        if n == 0:
            break
        body += rest[:n]
        rest = rest[n + 2:]
    return head, body, sizes


PROG = re.compile(rb"\t<programme .*?</programme>\n", re.S)


def canon(b):
    """Canonical: chunk framing removed, <programme> order sorted (random in Go)."""
    head, body, _ = dechunk(b)
    progs = sorted(PROG.findall(body))
    body = PROG.sub(b"", body) + b"".join(progs)
    return head, body


def parse(raw):
    """Responses on one connection: [(status line, {header: [values]}, body)]."""
    out = []
    while raw.startswith(b"HTTP/"):
        head, sep, rest = raw.partition(b"\r\n\r\n")
        if not sep:
            out.append((head.split(b"\r\n")[0], {}, b"<incomplete head>")); break
        lines = head.split(b"\r\n")
        hdr = {}
        for l in lines[1:]:
            k, _, v = l.partition(b":")
            hdr.setdefault(k.strip().lower(), []).append(v.strip())
        if b"chunked" in b",".join(hdr.get(b"transfer-encoding", [])).lower():
            _, body, _ = dechunk(head + b"\r\n\r\n" + rest)
            # skip to the end of the chunked body (terminating 0 chunk)
            end = rest.find(b"\r\n0\r\n\r\n")
            rest = rest[end + 7:] if end >= 0 else b""
        elif b"content-length" in hdr:
            n = int(hdr[b"content-length"][0])
            if rest.startswith(b"HTTP/1.") or len(rest) < n:  # HEAD: no body follows
                body, rest = b"", rest
            else:
                body, rest = rest[:n], rest[n:]
        else:
            code = lines[0].split(b" ")[1] if len(lines[0].split(b" ")) > 1 else b""
            if code.startswith(b"1") or code in (b"204", b"304") or rest.startswith(b"HTTP/1."):
                body = b""
            else:
                body, rest = rest, b""  # until close
        out.append((lines[0], hdr, body))
        raw = rest
    if raw:
        out.append((b"<trailing data>", {}, raw[:200]))
    return out


FRAMING = {b"date", b"content-length", b"transfer-encoding"}


def semantic(a, b, canon_epg=False):
    """None if a and b are semantically equal, else the reason."""
    ra, rb = parse(a), parse(b)
    if len(ra) != len(rb):
        return f"{len(ra)} vs {len(rb)} responses"
    for i, ((sa, ha, ba), (sb, hb, bb)) in enumerate(zip(ra, rb)):
        if sa != sb:
            return f"response {i}: status {sa!r} vs {sb!r}"
        strip = lambda h: {k: v for k, v in h.items() if k not in FRAMING}
        if strip(ha) != strip(hb):
            return f"response {i}: headers {sorted(strip(ha).items())} vs {sorted(strip(hb).items())}"
        if b"content-length" in ha and ha[b"content-length"] != hb.get(b"content-length") and (ba or bb):
            return f"response {i}: Content-Length {ha[b'content-length']} vs {hb.get(b'content-length')}"
        if canon_epg:
            ba, bb = PROG.sub(b"", ba) + b"".join(sorted(PROG.findall(ba))), PROG.sub(b"", bb) + b"".join(sorted(PROG.findall(bb)))
        if ba != bb:
            return f"response {i}: body {len(ba)} vs {len(bb)} bytes"
    return None


def statuses(b):
    return [r[0].split(b" ")[1] if len(r[0].split(b" ")) > 1 else r[0] for r in parse(b)]


def show(b, n=700):
    return repr(b[:n])[2:-1]


def main():
    ref, new, mode = sys.argv[1:4]
    fails = 0
    if mode in ("api", "proto"):
        cases = api_cases() if mode == "api" else proto_cases()
        star = 0
        for name, parts in cases:
            a, b = mask(talk(ref, parts)), mask(talk(new, parts))
            if a == b:
                print(f"IDENT  {name}  ({len(a)} bytes)")
                continue
            a2 = mask(talk(ref, parts))
            talk(new, parts)  # same requests on both sides: a repeated rescan changes the lineup
            epg = "epg.xml" in name or "sequence" in name or "pipelining" in name
            if (a2 != a or epg) and canon(a) == canon(b) and canon(a2) == canon(a):
                star += 1
                print(f"IDENT* {name}  ({len(a)} bytes; reference itself not reproducible, canonically identical)")
                continue
            epg_ok = semantic(a, b, canon_epg=epg)
            if epg_ok is None:
                star += 1
                print(f"SAME   {name}  (ref {len(a)}, new {len(b)} bytes; semantically identical)")
                continue
            if mode == "proto" and statuses(a) == statuses(b) and all(
                    not st.startswith(b"2") for st in statuses(a)):
                star += 1
                print(f"ERRTXT {name}  status {[x.decode() for x in statuses(a)]} equal, text differs: {epg_ok}")
                continue
            if mode == "proto" and name in KNOWN and epg_ok.startswith(KNOWN[name][0]):
                star += 1
                print(f"KNOWN  {name}  {KNOWN[name][1]} ({epg_ok[:120]})")
                continue
            fails += 1
            print(f"    {epg_ok}")
            print(f"DIFF   {name}  ref={len(a)} new={len(b)} bytes (ref second request {'same' if a2 == a else 'different'})")
            i = next((k for k in range(min(len(a), len(b))) if a[k] != b[k]), min(len(a), len(b)))
            print(f"    first difference at byte {i}")
            print(f"    ref: {show(a[max(0, i - 200):], 500)}")
            print(f"    new: {show(b[max(0, i - 200):], 500)}")
        print(f"cases: {len(cases)}, byte-identical: {len(cases) - fails - star}, "
              f"semantically identical or known (IDENT*, SAME, ERRTXT, KNOWN): {star}, different: {fails}")
    else:  # stream: head byte by byte, body (without chunk framing) on the first N bytes
        n = int(sys.argv[4]) if len(sys.argv) > 4 else 1 << 20
        for path in (b"/auto/v10000", b"/auto/v10003"):
            r = req(b"GET", path, extra=CLOSE)
            a, b = talk(ref, [r], limit=n + 65536, wait=20), talk(new, [r], limit=n + 65536, wait=20)
            ha, ba, sa = dechunk(mask(a))
            hb, bb, sb = dechunk(mask(b))
            ok_h = semantic(ha + b"\r\n\r\n", hb + b"\r\n\r\n") is None
            ok_b = ba[:n] == bb[:n] and len(ba) > 0
            print(f"{'IDENT ' if ok_h else 'DIFF  '} head {path.decode()}: {show(ha, 400)}")
            if not ok_h:
                print(f"       new: {show(hb, 400)}")
            print(f"{'IDENT ' if ok_b else 'DIFF  '} body {path.decode()} without chunk framing, first {min(n, len(ba))} bytes (ref {len(ba)}, new {len(bb)} received)")
            print(f"       chunk sizes ref: {sa[:8]} new: {sb[:8]}")
            fails += (not ok_h) + (not ok_b)
    sys.exit(1 if fails else 0)


if __name__ == "__main__":
    main()
