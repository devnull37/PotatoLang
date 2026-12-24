import shutil
import subprocess

COMMANDS = {}


def command(func):
    COMMANDS[func.__name__] = func
    return func


@command
def clean(args):
    shutil.rmtree('build')


def dispatch(name, args):
    return COMMANDS[name](args)


class Shell:
    def do_test(self, args):
        return subprocess.run(['pytest', *args]).returncode

    def run_line(self, line):
        name, *args = line.split()
        return getattr(self, 'do_' + name)(args)
