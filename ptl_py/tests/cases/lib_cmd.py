import cmd
import io
import sys


class Shell(cmd.Cmd):
    intro = 'Welcome'
    prompt = '> '

    def __init__(self, *args, **kwargs):
        super().__init__(*args, **kwargs)
        self.total = 0

    def do_add(self, arg):
        """Add numbers to the total.
        Usage: add 1 2
            (indented)
        """
        self.total += sum(int(x) for x in arg.split())
        print(self.total, file=self.stdout)

    def do_show(self, arg):
        'Show the total'
        self.stdout.write(f'total={self.total}\n')

    def do_secret(self, arg):
        self.stdout.write('shh\n')

    def do_shell(self, arg):
        self.stdout.write(f'shell({arg})\n')

    def help_topic(self):
        self.stdout.write('About a topic\n')

    def help_show(self):
        self.stdout.write('custom show help\n')

    def do_quit(self, arg):
        return True

    do_EOF = do_quit


script = ['help', 'add 1 2', '', 'show', 'help add', 'help show', 'help topic', 'help secret', 'help nope',
          '?add', '!ls -l', 'bogus thing', 'secret', '   ', '.x', 'quit']
out = io.StringIO()
s = Shell(stdout=out)
s.cmdqueue = list(script)
s.cmdloop()
print(out.getvalue())

out = io.StringIO()
s = Shell(stdin=io.StringIO('add 5\nshow\n'), stdout=out)
s.use_rawinput = False
s.cmdloop('Custom intro')
print(out.getvalue())


class Echo(cmd.Cmd):
    def default(self, line):
        print('got', line)
        return line == 'EOF'

    def precmd(self, line):
        return line.upper() if line.startswith('x') else line

    def postcmd(self, stop, line):
        print('post', repr(line), bool(stop))
        return stop

    def preloop(self):
        print('pre')

    def postloop(self):
        print('done')


Echo().cmdloop()
print(Echo().parseline('?foo bar'), Echo().parseline('!x'), Echo().parseline('  run  fast '), Echo().parseline(''))
c = cmd.Cmd()
c.columnize([f'command_{i:02d}' for i in range(23)])
c.columnize(['a'] * 3, 4)
c.columnize([])
c.columnize(['x' * 100, 'y'])
print(c.completenames('he'), c.prompt, c.lastcmd == '')
