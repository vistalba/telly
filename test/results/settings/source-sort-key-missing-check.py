
got = lineup(); print(got)
assert [n for n, _ in got] == ["42", "10000", "10001", "10002", "10003", "10004"] and got[1][1] == "Test Eins HD", got
assert "the provided sort key (x-sort) doesn" in log and "the order is kept" in log, log
print("order kept, warning logged")
