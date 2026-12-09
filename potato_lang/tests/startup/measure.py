# S1 startup meter: user-mode instructions (perf_event_open) and wall ms, min of N.
# usage: python3 measure.py N binary -- args...   (cwd must hold the program)
import os, sys, time
sys.path.insert(0, os.path.join(os.path.dirname(__file__), '..', 'yukon_p6', 'p6c-tools'))
import pc
n = int(sys.argv[1]); cmd = sys.argv[2:]
for _ in range(3): pc.run(cmd, dict(os.environ))
rs = [pc.run(cmd, dict(os.environ)) for _ in range(n)]
print("%-34s instr(min)=%9d  wall_ms(min)=%.3f  wall_ms(med)=%.3f" % (" ".join(os.path.basename(c) for c in cmd[:3]), min(r[0] for r in rs), min(r[2] for r in rs), sorted(r[2] for r in rs)[n//2]))
