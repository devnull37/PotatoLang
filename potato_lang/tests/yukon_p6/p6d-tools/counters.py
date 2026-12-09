"""P6c's perf_event_open events, with child-exit validation and failure cleanup."""
import os
import signal
import struct
import time
from pc import opener


def run(cmd, env, cpu):
    r, w = os.pipe()
    pid = os.fork()
    if pid == 0:
        try:
            os.close(w)
            os.read(r, 1)
            os.close(r)
            os.sched_setaffinity(0, {cpu})
            null = os.open('/dev/null', os.O_WRONLY)
            os.dup2(null, 1)
            os.dup2(null, 2)
            os.close(null)
            os.execve(cmd[0], cmd, env)
        except BaseException:
            os._exit(127)
    os.close(r)
    fds = []
    waited = False
    try:
        fds.append(opener(1, pid))
        fds.append(opener(0, pid))
        start = time.perf_counter()
        os.write(w, b'x')
        _, status = os.waitpid(pid, 0)
        waited = True
        elapsed = (time.perf_counter() - start) * 1000
        if os.waitstatus_to_exitcode(status) != 0:
            raise RuntimeError(f'counted child failed: {cmd}: {status}')
        ins, cyc = [struct.unpack('Q', os.read(fd, 8))[0] for fd in fds]
        return ins, cyc, elapsed
    finally:
        os.close(w)
        for fd in fds:
            os.close(fd)
        if not waited:
            os.kill(pid, signal.SIGKILL)  # Only the child created above.
            os.waitpid(pid, 0)
