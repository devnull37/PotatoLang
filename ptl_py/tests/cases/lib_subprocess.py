import subprocess
from subprocess import CompletedProcess, CalledProcessError, TimeoutExpired


def p(f):
    try:
        print(repr(f()))
    except BaseException as e:
        print('!', type(e).__name__, e)


print(subprocess.PIPE, subprocess.STDOUT, subprocess.DEVNULL)
c = CompletedProcess(['ls', '-l'], 0)
print(c)
print(CompletedProcess('x', 2, 'out\n', ''))
print(c.args, c.returncode, c.stdout, c.stderr)
p(lambda: c.check_returncode())
p(lambda: CompletedProcess(['false'], 1, b'', b'e').check_returncode())
e = CalledProcessError(3, ['git', 'status'], 'o', 'err')
print(e)
print(e.returncode, e.cmd, e.output, e.stdout, e.stderr)
print(isinstance(e, subprocess.SubprocessError), isinstance(e, Exception), isinstance(e, OSError))
t = TimeoutExpired('sleep 9', 1.5)
print(t, t.timeout, t.cmd)
p(lambda: subprocess.run(['x'], input='a', stdin=subprocess.PIPE))
p(lambda: subprocess.run(['x'], capture_output=True, stdout=subprocess.PIPE))
p(lambda: subprocess.check_output(['x'], stdout=subprocess.PIPE))
