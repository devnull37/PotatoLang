import tracemalloc

print(tracemalloc.is_tracing(), tracemalloc.get_traced_memory())
try:
    tracemalloc.take_snapshot()
except RuntimeError as e:
    print(e)
tracemalloc.start()
data = [bytes(1000) for _ in range(200)]
current, peak = tracemalloc.get_traced_memory()
print(tracemalloc.is_tracing(), isinstance(current, int), 0 <= current <= peak, tracemalloc.get_traceback_limit())
del data
tracemalloc.reset_peak()
current, peak = tracemalloc.get_traced_memory()
print(current <= peak)
snapshot = tracemalloc.take_snapshot()
print(type(snapshot).__name__, isinstance(snapshot.statistics('lineno'), list))
tracemalloc.clear_traces()
tracemalloc.stop()
print(tracemalloc.is_tracing(), tracemalloc.get_traced_memory())
for bad in (0, -1):
    try:
        tracemalloc.start(bad)
    except ValueError as e:
        print(e)
