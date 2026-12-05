# Lokaler Test-Stream-Server: liefert data/test.ts gedrosselt unter /streamN.ts aus.
# Zaehlt parallele und gesamte Verbindungen (GET /stats).
import http.server, socketserver, threading, time, json, os, sys
TS = open(os.path.join(os.path.dirname(__file__), "test.ts"), "rb").read()
RATE = int(os.environ.get("RATE", "131072"))  # Bytes/s
lock = threading.Lock(); stats = {"active": 0, "max_active": 0, "total": 0, "paths": []}
class H(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.0"
    def log_message(self, *a): sys.stderr.write("%s %s\n" % (self.address_string(), a[0] % a[1:]))
    def do_GET(self):
        if self.path == "/stats":
            b = json.dumps(stats).encode(); self.send_response(200)
            self.send_header("Content-Type", "application/json"); self.send_header("Content-Length", str(len(b)))
            self.end_headers(); self.wfile.write(b); return
        if not (self.path.startswith("/stream") and self.path.endswith(".ts")):
            self.send_error(404); return
        with lock:
            stats["active"] += 1; stats["total"] += 1; stats["paths"].append(self.path)
            stats["max_active"] = max(stats["max_active"], stats["active"])
        try:
            self.send_response(200); self.send_header("Content-Type", "video/mp2t")
            self.send_header("Content-Length", str(len(TS))); self.end_headers()
            chunk = max(1, RATE // 10)
            for i in range(0, len(TS), chunk):
                self.wfile.write(TS[i:i + chunk]); time.sleep(0.1)
        except (BrokenPipeError, ConnectionResetError):
            pass
        finally:
            with lock: stats["active"] -= 1
class S(socketserver.ThreadingMixIn, http.server.HTTPServer): daemon_threads = True
S(("0.0.0.0", 8000), H).serve_forever()
