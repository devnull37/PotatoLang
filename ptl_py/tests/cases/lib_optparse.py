import sys
from optparse import OptionParser, OptionGroup, Option, OptionValueError, OptionConflictError, OptionError, TitledHelpFormatter, IndentedHelpFormatter, SUPPRESS_HELP, SUPPRESS_USAGE, Values, make_option

sys.argv[0] = 'tool.py'


def build(**kw):
    p = OptionParser(usage='usage: %prog [options] FILE...', version='%prog 1.2', description='A tool that does things with files; this description is long enough that it has to be wrapped over more than one line.', epilog='See also: nothing.', **kw)
    p.add_option('-f', '--file', dest='filename', metavar='FILE', help='write report to FILE')
    p.add_option('-q', '--quiet', action='store_false', dest='verbose', default=True, help="don't print status messages to stdout")
    p.add_option('-n', type='int', dest='num', default='7', help='a number (default: %default)')
    p.add_option('--rate', type=float, help='rate, default %default')
    p.add_option('-v', action='count', dest='level', default=0)
    p.add_option('--mode', type='choice', choices=['fast', 'slow'], default='fast', help='one of fast or slow [%default]')
    p.add_option('-I', action='append', dest='include')
    p.add_option('--on', action='append_const', const='on', dest='flags')
    p.add_option('--off', action='append_const', const='off', dest='flags')
    p.add_option('--k', action='store_const', const=42, dest='answer')
    p.add_option('--pair', nargs=2, help='two values')
    p.add_option('--secret', help=SUPPRESS_HELP)
    p.add_option('--a-very-long-option-name-indeed', metavar='SOMETHING', help='this option has a very long name so the help text must start on the next line of the output')
    g = OptionGroup(p, 'Dangerous Options', 'Caution: use these options at your own risk.  It is believed that some of them bite.')
    g.add_option('-g', action='store_true', help='Group option.')
    p.add_option_group(g)
    return p


p = build()
p.print_help()
print('----')
p.print_usage()
p.print_version()
opts, args = p.parse_args(['-f', 'out', '-q', 'a', '--rate=2.5', '-vvv', '--mode', 'slow', '-Ix', '-I', 'y', '--on', '--off', '--k', '--pair', '1', '2', 'b', '--', '-c'])
print(sorted(vars(opts).items()), args)
print(opts.filename, opts.num, opts)  if False else None
opts, args = p.parse_args(['-n', '0x1f', '-vqfdata', '--fil=z', '--ver'[:0] or '--quiet', '-g'])
print(opts.num, opts.level, opts.verbose, opts.filename, opts.g, args)
print(p.parse_args(['-n010'])[0].num, p.parse_args(['-n', '0b101'])[0].num, p.parse_args(['-n', '-5'])[0].num)
for bad in (['-n', 'abc'], ['--rate', 'x'], ['--mode', 'medium'], ['--nope'], ['-z'], ['-f'], ['--pair', '1'], ['--quiet=1'], ['--o'], ['--version'], ['--help-me']):
    sys.stderr = sys.stdout
    try:
        p.parse_args(bad)
    except SystemExit as e:
        print('exit', e.code)
    finally:
        sys.stderr = sys.__stderr__
for bad in (['x'], ['-ab'], ['--'], ['-'], [1]):
    try:
        p.add_option(*bad)
    except (OptionError, TypeError) as e:
        print(type(e).__name__, e)
for kw in ({'action': 'nope'}, {'type': 'weird'}, {'action': 'store_true', 'type': 'int'}, {'type': 'choice'}, {'choices': ['a'], 'type': 'int'}, {'const': 1}, {'action': 'store_true', 'nargs': 2}, {'action': 'callback'}, {'callback': print}, {'foo': 1, 'bar': 2}):
    try:
        Option('-x', **kw)
    except OptionError as e:
        print(e)
try:
    p.add_option('-f', '--other')
except OptionConflictError as e:
    print(e)

q = OptionParser(conflict_handler='resolve', add_help_option=False, formatter=TitledHelpFormatter(), prog='q')
q.add_option('-a', '--all', help='first')
q.add_option('-a', '--any', help='second')
print(q.format_help())
print(q.get_option('-a').help, q.has_option('--all'), q.get_option('--all'))
q.remove_option('--all')
print(q.has_option('--all'), q.defaults == {'all': None, 'any': None})


def cb(option, opt_str, value, parser, extra, key=None):
    if value == 'bad':
        raise OptionValueError('bad value for %s' % opt_str)
    parser.values.seen = (str(option), opt_str, value, extra, key, list(parser.rargs), list(parser.largs))


r = OptionParser(usage=SUPPRESS_USAGE, prog='r')
r.add_option('-c', '--call', action='callback', callback=cb, type='string', callback_args=('X',), callback_kwargs={'key': 'K'})
r.set_defaults(seen=None, other=3)
r.disable_interspersed_args()
o, a = r.parse_args(['-c', 'v', 'stop', '-c', 'w'])
print(o.seen, o.other, a, r.get_usage() == '', r.get_default_values())
sys.stderr = sys.stdout
try:
    r.parse_args(['--call=bad'])
except SystemExit as e:
    print('exit', e.code)
sys.stderr = sys.__stderr__
v = Values({'x': 1})
v.ensure_value('y', []).append(2)
print(v, v == {'x': 1, 'y': [2]}, v == Values({'x': 1, 'y': [2]}))
s = OptionParser(option_list=[make_option('--num', type='int', help='n')], prog='s', formatter=IndentedHelpFormatter(width=50, max_help_position=30))
print(s.format_help())
print(s.parse_args(args=['--nu', '3'], values=Values())[0])
