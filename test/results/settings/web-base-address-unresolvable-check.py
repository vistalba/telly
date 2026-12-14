
assert "base address does not resolve here" in log and "starting anyway" in log, log
st, loc = redirect(lineup()[0][0]); assert st == 301, st
import http.client, json
c = http.client.HTTPConnection("127.0.0.1", 27077, timeout=10); c.request("GET", "/discover.json")
d = json.loads(c.getresponse().read()); assert d["BaseURL"] == "http://tv.example.invalid:8080", d
print("starts with a warning, BaseURL uses the host name")
