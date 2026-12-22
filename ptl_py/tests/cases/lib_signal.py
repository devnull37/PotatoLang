import signal
import sys


def p(f):
    try:
        print(repr(f()))
    except BaseException as e:
        print('!', type(e).__name__, e)


print(int(signal.SIGINT), int(signal.SIGTERM), int(signal.SIGKILL), int(signal.SIGALRM), int(signal.SIGHUP))
print(signal.SIGINT == 2, signal.SIGINT.name, signal.Signals(15).name, signal.SIGTERM.value, int(signal.SIG_DFL), int(signal.SIG_IGN))
p(lambda: signal.getsignal(signal.SIGINT) is signal.default_int_handler)
p(lambda: signal.getsignal(signal.SIGTERM) == signal.SIG_DFL)


def handler(signum, frame):
    print('got', signum, frame is None or frame is not None)


old = signal.signal(signal.SIGTERM, handler)
print(int(old), signal.getsignal(signal.SIGTERM) is handler)
signal.raise_signal(signal.SIGTERM)
print(signal.signal(signal.SIGTERM, signal.SIG_IGN) is handler)
signal.raise_signal(signal.SIGTERM)
print('ignored')
p(lambda: signal.signal(signal.SIGKILL, handler))
p(lambda: signal.signal(signal.SIGUSR1, 'x'))
p(lambda: signal.signal(999, handler))
print(signal.alarm(0))
try:
    signal.raise_signal(signal.SIGINT)
except KeyboardInterrupt:
    print('interrupted')
