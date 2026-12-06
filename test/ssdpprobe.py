#!/usr/bin/env python3
"""SSDP: M-SEARCH an ein Ziel senden, Antworten sammeln; zusaetzlich NOTIFY-Pakete mitschneiden.
Aufruf: ssdpprobe.py <ziel-ip> <sekunden>"""
import socket, struct, sys, time
target, secs = sys.argv[1], float(sys.argv[2])
out = []
# NOTIFY (Multicast) mitschneiden
m = socket.socket(socket.AF_INET, socket.SOCK_DGRAM, socket.IPPROTO_UDP)
m.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
m.bind(("", 1900))
m.setsockopt(socket.IPPROTO_IP, socket.IP_ADD_MEMBERSHIP, struct.pack("4s4s", socket.inet_aton("239.255.255.250"), socket.inet_aton("0.0.0.0")))
m.settimeout(0.2)
u = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
u.settimeout(0.2)
for st in (b"ssdp:all", b"upnp:rootdevice", b"urn:schemas-upnp-org:device:MediaServer:1"):
    msg = b"M-SEARCH * HTTP/1.1\r\nHOST: 239.255.255.250:1900\r\nMAN: \"ssdp:discover\"\r\nMX: 1\r\nST: " + st + b"\r\n\r\n"
    u.sendto(msg, (target, 1900))
    u.sendto(msg, ("239.255.255.250", 1900))
end = time.time() + secs
while time.time() < end:
    for s, kind in ((u, "REPLY"), (m, "MCAST")):
        try:
            d, a = s.recvfrom(65536)
        except socket.timeout:
            continue
        if a[0] == target:
            out.append((kind, d))
for kind, d in sorted(set(out)):
    print(kind, repr(d))
