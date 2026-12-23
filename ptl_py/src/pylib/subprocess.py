"""Run commands through the host, when the sandbox allows it (PermissionError otherwise)."""
import _legacy
import os
import sys

PIPE = -1
STDOUT = -2
DEVNULL = -3


class SubprocessError(Exception):
    pass


class CalledProcessError(SubprocessError):
    def __init__(self, returncode, cmd, output=None, stderr=None):
        self.returncode = returncode
        self.cmd = cmd
        self.output = output
        self.stderr = stderr

    def __str__(self):
        if self.returncode and self.returncode < 0:
            return f"Command '{self.cmd}' died with <Signals: {-self.returncode}>."
        return f"Command '{self.cmd}' returned non-zero exit status {self.returncode}."

    @property
    def stdout(self):
        return self.output


class TimeoutExpired(SubprocessError):
    def __init__(self, cmd, timeout, output=None, stderr=None):
        self.cmd = cmd
        self.timeout = timeout
        self.output = output
        self.stderr = stderr

    def __str__(self):
        return f"Command '{self.cmd}' timed out after {self.timeout} seconds"

    @property
    def stdout(self):
        return self.output


class CompletedProcess:
    __class_getitem__ = classmethod(type(list[int]))

    def __init__(self, args, returncode, stdout=None, stderr=None):
        self.args = args
        self.returncode = returncode
        self.stdout = stdout
        self.stderr = stderr

    def __repr__(self):
        parts = [f'args={self.args!r}', f'returncode={self.returncode!r}']
        if self.stdout is not None:
            parts.append(f'stdout={self.stdout!r}')
        if self.stderr is not None:
            parts.append(f'stderr={self.stderr!r}')
        return f"{type(self).__name__}({', '.join(parts)})"

    def check_returncode(self):
        if self.returncode:
            raise CalledProcessError(self.returncode, self.args, self.stdout, self.stderr)


def _execute(args, shell, cwd, env, input, timeout):
    """(returncode, stdout, stderr) as text from the host."""
    if isinstance(args, (str, bytes, os.PathLike)):
        cmd = os.fsdecode(args) if isinstance(args, bytes) else os.fspath(args)
    else:
        cmd = [a.decode() if isinstance(a, bytes) else os.fspath(a) for a in args]
    options = {}
    if shell:
        options['shell'] = True
    if cwd is not None:
        options['cwd'] = os.fspath(cwd)
    if env is not None:
        options['env'] = dict(env)
    if input is not None:
        options['input'] = input if isinstance(input, str) else bytes(input).decode('utf-8', 'replace')
    if timeout is not None:
        options['timeout'] = timeout
    try:
        r = _legacy.call('subprocess.run', cmd, **options)
    except PermissionError:
        raise
    except OSError as e:
        message = str(e)
        if 'timed out' in message:
            raise TimeoutExpired(args, timeout)
        if 'No such file' in message:
            name = cmd if isinstance(cmd, str) else cmd[0]
            raise FileNotFoundError(2, 'No such file or directory', name)
        raise
    return r['returncode'], r['stdout'], r['stderr']


def run(args, *, stdin=None, input=None, stdout=None, stderr=None, capture_output=False, shell=False, cwd=None,
        timeout=None, check=False, encoding=None, errors=None, text=None, env=None, universal_newlines=None):
    if input is not None and stdin is not None:
        raise ValueError('stdin and input arguments may not both be used.')
    if capture_output:
        if stdout is not None or stderr is not None:
            raise ValueError('stdout and stderr arguments may not be used with capture_output.')
        stdout = stderr = PIPE
    if input is None and stdin is not None and hasattr(stdin, 'read'):
        input = stdin.read()
    textual = bool(text or universal_newlines or encoding or errors)
    code, out, err = _execute(args, shell, cwd, env, input, timeout)
    if stderr == STDOUT:
        out, err = out + err, None

    def deliver(data, target, standard):
        if target == DEVNULL or data is None:
            return None
        if target == PIPE:
            if textual:
                return data.replace('\r\n', '\n').replace('\r', '\n')
            return data.encode('utf-8', 'replace')
        stream = standard if target is None else target
        if data:
            try:
                stream.write(data)
            except TypeError:
                stream.write(data.encode('utf-8', 'replace'))
        return None

    out = deliver(out, stdout, sys.stdout)
    err = deliver(err, stderr, sys.stderr)
    if check and code:
        raise CalledProcessError(code, args, out, err)
    return CompletedProcess(args, code, out, err)


def call(*popenargs, timeout=None, **kwargs):
    return run(*popenargs, timeout=timeout, **kwargs).returncode


def check_call(*popenargs, **kwargs):
    code = call(*popenargs, **kwargs)
    if code:
        cmd = kwargs.get('args')
        raise CalledProcessError(code, popenargs[0] if cmd is None else cmd)
    return 0


def check_output(*popenargs, timeout=None, **kwargs):
    for key in ('stdout', 'check'):
        if key in kwargs:
            raise ValueError(f'{key} argument not allowed, it will be overridden.')
    return run(*popenargs, stdout=PIPE, timeout=timeout, check=True, **kwargs).stdout


def getstatusoutput(cmd, *, encoding=None, errors=None):
    r = run(cmd, shell=True, stdout=PIPE, stderr=STDOUT, text=True)
    out = r.stdout
    if out[-1:] == '\n':
        out = out[:-1]
    return r.returncode, out


def getoutput(cmd, *, encoding=None, errors=None):
    return getstatusoutput(cmd)[1]


class _Pipe:
    """The input side of Popen: collects text until the command runs."""

    def __init__(self):
        self.parts = []
        self.closed = False

    def write(self, data):
        self.parts.append(data if isinstance(data, str) else bytes(data).decode('utf-8', 'replace'))
        return len(data)

    def flush(self):
        pass

    def close(self):
        self.closed = True


class Popen:
    __class_getitem__ = classmethod(type(list[int]))
    pid = 2

    def __init__(self, args, bufsize=-1, executable=None, stdin=None, stdout=None, stderr=None, shell=False, cwd=None,
                 env=None, text=None, encoding=None, errors=None, universal_newlines=None, **ignored):
        _legacy.require('subprocess', 'subprocess.Popen')
        self.args = args
        self.returncode = None
        self.stdin = _Pipe() if stdin == PIPE else None
        textual = bool(text or universal_newlines or encoding or errors)
        self._options = dict(stdout=stdout, stderr=stderr, shell=shell, cwd=cwd, env=env, text=textual)
        if stdin != PIPE and stdin is not None:
            self._options['stdin'] = stdin
        self._out = self._err = None
        self._streams = {}

    def _finish(self, input=None, timeout=None):
        if self.returncode is None:
            if input is None and self.stdin is not None:
                input = ''.join(self.stdin.parts)
            r = run(self.args, input=input, timeout=timeout, **self._options)
            self.returncode, self._out, self._err = r.returncode, r.stdout, r.stderr

    def communicate(self, input=None, timeout=None):
        self._finish(input, timeout)
        return self._out, self._err

    def wait(self, timeout=None):
        self._finish(None, timeout)
        return self.returncode

    def poll(self):
        return self.wait()

    def _stream(self, name, target):
        if target != PIPE:
            return None
        if name not in self._streams:
            import io
            self._finish()
            data = self._out if name == 'out' else self._err
            self._streams[name] = io.StringIO(data) if self._options['text'] else io.BytesIO(data)
        return self._streams[name]

    @property
    def stdout(self):
        return self._stream('out', self._options['stdout'])

    @property
    def stderr(self):
        return self._stream('err', self._options['stderr'])

    def kill(self):
        pass

    terminate = kill

    def send_signal(self, sig):
        pass

    def __enter__(self):
        return self

    def __exit__(self, *exc):
        self._finish()
