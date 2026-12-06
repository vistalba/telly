
multi = [n for n, name in lineup() if name.startswith("Fünf")]
assert multi, lineup()
for n in multi:
    st, loc = redirect(n); print(n, st, loc)
    assert (st, loc) == (301, "http://udpxy.example.invalid:4022/udp/239.1.2.3:1234/"), (st, loc)
st, loc = redirect("7"); print("7", st, loc); assert loc.startswith("http://streamsrv:8000/"), loc
print("multicast redirected to udpxy, other channels unchanged")
