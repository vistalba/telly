#!/usr/bin/env python3
"""Runs a check script against one telly instance (settings fixed in 2.0.1, test/15-settings.sh).
Usage: fixedcheck.py <port> <logfile> <checkfile>. The check can use lineup() -> [(number, name)],
redirect(n) -> (status, Location) and log (start-up log text); it fails with an AssertionError."""
import sys, json, http.client
PORT = int(sys.argv[1])
log = open(sys.argv[2], encoding="utf-8").read()
def lineup():
    c = http.client.HTTPConnection("127.0.0.1", PORT, timeout=10); c.request("GET", "/lineup.json")
    return [(x["GuideNumber"], x["GuideName"]) for x in json.loads(c.getresponse().read())]
def redirect(n):
    c = http.client.HTTPConnection("127.0.0.1", PORT, timeout=10); c.request("GET", "/auto/v%s" % n)
    r = c.getresponse(); r.read(); return r.status, r.getheader("Location")
exec(open(sys.argv[3], encoding="utf-8").read())
