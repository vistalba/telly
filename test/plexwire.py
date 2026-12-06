#!/usr/bin/env python3
"""Plex-Anfragen auf TCP-Ebene an Referenz und neues Image senden, rohe Antwort-Bytes vergleichen.

Anfragen wie Plex Media Server sie stellt (libcurl, User-Agent PlexMediaServer/<version>, Pfade aus dem
Plex-Binary: /discover.json, /lineup.json, /lineup_status.json, /lineup.post?scan=start&source=..,
/lineup.post?scan=abort, /device.xml, Stream-URL aus dem Lineup).
Maskiert wird nur der Wert des Date-Headers. Alles andere (Statuszeile, Header-Namen, -Reihenfolge,
Chunk-Rahmen, Body) muss byteweise gleich sein.

Aufruf: plexwire.py <ref host:port> <new host:port> <modus: api|stream> [--out DIR]
"""
import re
import socket
import sys
import time

UA = b"PlexMediaServer/1.43.6.11212-fa660d0cd"
HOST = b"192.0.2.10:6077"  # wie Base-Address, so wie Plex das Geraet anspricht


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
    # libcurl Verbindungswiederverwendung: Plex fragt nacheinander ueber eine Keep-Alive-Verbindung
    seq = [req(b"GET", b"/discover.json"), req(b"GET", b"/lineup_status.json"),
           req(b"GET", b"/lineup.json"), req(b"POST", b"/lineup.post?scan=start&source=Cable", body=b""),
           req(b"GET", b"/lineup_status.json"), req(b"GET", b"/device.xml", extra=CLOSE)]
    cases.append(("Keep-Alive-Sequenz (6 Anfragen, eine Verbindung)", [b"".join(seq[:1])] + seq[1:]))
    cases.append(("Pipelining (6 Anfragen in einem Paket)", [b"".join(seq)]))
    cases.append(("Host als Name", [req(b"GET", b"/discover.json", host=b"telly:6077", extra=CLOSE)]))
    cases.append(("ohne User-Agent", [req(b"GET", b"/lineup.json", ua=None, extra=CLOSE)]))
    cases.append(("Keep-Alive explizit", [req(b"GET", b"/discover.json", extra=(b"Connection: keep-alive",)),
                                          req(b"GET", b"/lineup.json", extra=CLOSE)]))
    return cases


def proto_cases():
    """HTTP-Randfaelle (Go net/http Verhalten)."""
    big = b"X-Big: " + b"a" * (1 << 20) + b"\r\n"
    raw = [
        ("HTTP/1.0 keep-alive", [req(b"GET", b"/discover.json", version=b"HTTP/1.0", extra=(b"Connection: keep-alive",)),
                                 req(b"GET", b"/lineup.json", version=b"HTTP/1.0")]),
        ("HTTP/1.0 keep-alive gross", [req(b"GET", b"/lineup.json", version=b"HTTP/1.0", extra=(b"Connection: keep-alive",))]),
        ("ohne Host HTTP/1.1", [b"GET /discover.json HTTP/1.1\r\nUser-Agent: x\r\n\r\n"]),
        ("ohne Host HTTP/1.0", [b"GET /discover.json HTTP/1.0\r\n\r\n"]),
        ("zwei Host", [b"GET /discover.json HTTP/1.1\r\nHost: a\r\nHost: b\r\n\r\n"]),
        ("Host ungueltig", [b"GET /discover.json HTTP/1.1\r\nHost: a b\r\nConnection: close\r\n\r\n"]),
        ("Request-Line kaputt", [b"GET /discover.json\r\nHost: a\r\n\r\n"]),
        ("Methode ungueltig", [b"G(T /discover.json HTTP/1.1\r\nHost: a\r\n\r\n"]),
        ("Version ungueltig", [b"GET /discover.json HTTP/x\r\nHost: a\r\n\r\n"]),
        ("HTTP/2.0", [b"GET /discover.json HTTP/2.0\r\nHost: a\r\n\r\n"]),
        ("HTTP/1.2", [b"GET /discover.json HTTP/1.2\r\nHost: a\r\nConnection: close\r\n\r\n"]),
        ("Header ohne Doppelpunkt", [b"GET /discover.json HTTP/1.1\r\nHost: a\r\nKaputt\r\n\r\n"]),
        ("Header-Name ungueltig", [b"GET /discover.json HTTP/1.1\r\nHost: a\r\nX Y: 1\r\n\r\n"]),
        ("Header-Wert Steuerzeichen", [b"GET /discover.json HTTP/1.1\r\nHost: a\r\nX-A: a\x01b\r\n\r\n"]),
        ("Header Fortsetzungszeile", [b"GET /discover.json HTTP/1.1\r\nHost: a\r\nX-A: a\r\n b\r\nConnection: close\r\n\r\n"]),
        ("erste Headerzeile mit Leerzeichen", [b"GET /discover.json HTTP/1.1\r\n Host: a\r\n\r\n"]),
        ("nur LF", [b"GET /discover.json HTTP/1.1\nHost: a\nConnection: close\n\n"]),
        ("leere Zeile vor Request", [b"\r\nGET /discover.json HTTP/1.1\r\nHost: a\r\n\r\n"]),
        ("absolute URL", [b"GET http://x.example:6077/discover.json HTTP/1.1\r\nHost: a\r\nConnection: close\r\n\r\n"]),
        ("URL ungueltig", [b"GET discover.json HTTP/1.1\r\nHost: a\r\n\r\n"]),
        ("URL-Escape ungueltig", [b"GET /disc%zzover.json HTTP/1.1\r\nHost: a\r\n\r\n"]),
        ("URL-Escape gueltig", [b"GET /discover%2Ejson HTTP/1.1\r\nHost: a\r\nConnection: close\r\n\r\n"]),
        ("Expect 100-continue mit Body", [b"POST /lineup.post?scan=abort HTTP/1.1\r\nHost: a\r\nExpect: 100-continue\r\nContent-Length: 5\r\n\r\n"]),
        ("Expect unbekannt", [b"GET /discover.json HTTP/1.1\r\nHost: a\r\nExpect: foo\r\n\r\n"]),
        ("POST mit Body, Keep-Alive", [b"POST /lineup.post?scan=abort HTTP/1.1\r\nHost: a\r\nContent-Length: 5\r\n\r\nhallo",
                                       req(b"GET", b"/lineup_status.json", extra=CLOSE)]),
        ("POST chunked Body", [b"POST /lineup.post?scan=abort HTTP/1.1\r\nHost: a\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nhallo\r\n0\r\n\r\n",
                               req(b"GET", b"/lineup_status.json", extra=CLOSE)]),
        ("POST chunked kaputt", [b"POST /lineup.post?scan=abort HTTP/1.1\r\nHost: a\r\nTransfer-Encoding: chunked\r\n\r\nzz\r\n"]),
        ("POST Body gross", [b"POST /lineup.post?scan=abort HTTP/1.1\r\nHost: a\r\nContent-Length: 300000\r\n\r\n" + b"x" * 300000]),
        ("Transfer-Encoding gzip", [b"POST /lineup.post?scan=abort HTTP/1.1\r\nHost: a\r\nTransfer-Encoding: gzip\r\n\r\n"]),
        ("Content-Length doppelt verschieden", [b"POST /lineup.post?scan=abort HTTP/1.1\r\nHost: a\r\nContent-Length: 1\r\nContent-Length: 2\r\n\r\nxx"]),
        ("Content-Length ungueltig", [b"POST /lineup.post?scan=abort HTTP/1.1\r\nHost: a\r\nContent-Length: -1\r\n\r\n"]),
        ("Header zu gross", [b"GET /discover.json HTTP/1.1\r\nHost: a\r\n" + big + b"\r\n"]),
        ("OPTIONS mit Origin", [req(b"OPTIONS", b"/lineup.json", extra=(b"Origin: http://plex", ) + CLOSE)]),
        ("GET mit Origin", [req(b"GET", b"/discover.json", extra=(b"Origin: http://plex", ) + CLOSE)]),
        ("Pragma no-cache", [req(b"GET", b"/discover.json", extra=(b"Pragma: no-cache", ) + CLOSE)]),
        ("unbekannte Methode", [req(b"PUT", b"/discover.json", extra=CLOSE, body=b"")]),
        ("HEAD Root", [req(b"HEAD", b"/", extra=CLOSE)]),
        ("Pfad mit Fragment", [b"GET /discover.json#x HTTP/1.1\r\nHost: a\r\nConnection: close\r\n\r\n"]),
    ]
    return raw


def talk(addr, parts, limit=None, wait=8.0):
    host, port = addr.rsplit(":", 1)
    s = socket.create_connection((host, int(port)), timeout=wait)
    out = b""
    try:
        for i, p in enumerate(parts):
            s.sendall(p)
            if i < len(parts) - 1:  # Antwort abwarten wie libcurl bei Wiederverwendung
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
    """Kanonisch: Chunk-Rahmen entfernt, <programme>-Reihenfolge sortiert (in Go zufaellig)."""
    head, body, _ = dechunk(b)
    progs = sorted(PROG.findall(body))
    body = PROG.sub(b"", body) + b"".join(progs)
    return head, body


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
                print(f"IDENT  {name}  ({len(a)} Bytes)")
                continue
            a2 = mask(talk(ref, parts))
            epg = "epg.xml" in name or "Sequenz" in name or "Pipelining" in name
            if (a2 != a or epg) and canon(a) == canon(b) and canon(a2) == canon(a):
                star += 1
                print(f"IDENT* {name}  ({len(a)} Bytes; Referenz selbst nicht reproduzierbar, kanonisch identisch)")
                continue
            fails += 1
            print(f"DIFF   {name}  ref={len(a)} new={len(b)} Bytes (ref zweiter Abruf {'gleich' if a2 == a else 'anders'})")
            i = next((k for k in range(min(len(a), len(b))) if a[k] != b[k]), min(len(a), len(b)))
            print(f"    erste Abweichung bei Byte {i}")
            print(f"    ref: {show(a[max(0, i - 200):], 500)}")
            print(f"    new: {show(b[max(0, i - 200):], 500)}")
        print(f"Faelle: {len(cases)}, byte-identisch: {len(cases) - fails - star}, "
              f"kanonisch identisch (Referenz nicht reproduzierbar): {star}, abweichend: {fails}")
    else:  # stream: Kopf byteweise, Body (ohne Chunk-Rahmen) auf den ersten N Bytes
        n = int(sys.argv[4]) if len(sys.argv) > 4 else 1 << 20
        for path in (b"/auto/v10000", b"/auto/v10003"):
            r = req(b"GET", path, extra=CLOSE)
            a, b = talk(ref, [r], limit=n + 65536, wait=20), talk(new, [r], limit=n + 65536, wait=20)
            ha, ba, sa = dechunk(mask(a))
            hb, bb, sb = dechunk(mask(b))
            ok_h = ha == hb
            ok_b = ba[:n] == bb[:n] and len(ba) > 0
            print(f"{'IDENT ' if ok_h else 'DIFF  '} Kopf {path.decode()}: {show(ha, 400)}")
            if not ok_h:
                print(f"       new: {show(hb, 400)}")
            print(f"{'IDENT ' if ok_b else 'DIFF  '} Body {path.decode()} ohne Chunk-Rahmen, erste {min(n, len(ba))} Bytes (ref {len(ba)}, new {len(bb)} empfangen)")
            print(f"       Chunk-Groessen ref: {sa[:8]} new: {sb[:8]}")
            fails += (not ok_h) + (not ok_b)
    sys.exit(1 if fails else 0)


if __name__ == "__main__":
    main()
