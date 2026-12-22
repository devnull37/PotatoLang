import configparser
import io
import os
from configparser import ConfigParser, ExtendedInterpolation


def p(f):
    try:
        print(repr(f()))
    except BaseException as e:
        print('!', type(e).__name__, e)


TEXT = '''
# comment
[DEFAULT]
ServerAliveInterval = 45
Compression: yes
root = /srv

[forge.example]
User = hg
multi = first
  second

  third
path = %(root)s/forge
pct = 100%%

; another
[topsecret.server.example]
Port = 50022
ForwardX11 = no
ratio=0.5
empty =
'''

config = ConfigParser()
config.read_string(TEXT)
print(config.sections(), config.has_section('forge.example'), config.has_section('DEFAULT'), 'DEFAULT' in config, len(config))
print(list(config))
for name in config:
    section = config[name]
    print(section, section.name, list(section), len(section))
    print(sorted(section.items()))
s = config['forge.example']
print(s['user'], s['USER'], s.get('port'), s.get('port', 22), repr(s['multi']), s['path'], s['pct'], s['compression'])
t = config['topsecret.server.example']
print(t.getint('port'), t.getboolean('forwardx11'), t.getfloat('ratio'), t.getint('nope'), t.getint('nope', 7), repr(t['empty']))
print(config.get('forge.example', 'user'), config.getint('topsecret.server.example', 'port'),
      config.get('forge.example', 'nope', fallback=None), config.get('nosection', 'x', fallback='f'),
      config.get('forge.example', 'path', raw=True), config.get('forge.example', 'path', vars={'root': '/tmp'}))
print(config.options('forge.example'))
print(config.items('topsecret.server.example'))
print(config.defaults())
print('user' in s, 'nope' in s, config.has_option('forge.example', 'compression'), config.has_option('x', 'y'))
p(lambda: config['nope'])
p(lambda: s['nope'])
p(lambda: config.get('nope', 'x'))
p(lambda: config.get('forge.example', 'nope'))
p(lambda: config.getboolean('forge.example', 'user'))
p(lambda: config.getint('forge.example', 'user'))
p(lambda: config.set('nope', 'a', 'b'))
p(lambda: config.set('forge.example', 'a', 5))
p(lambda: config.set('forge.example', 'a', '50%'))
p(lambda: config.add_section('forge.example'))
p(lambda: config.add_section('DEFAULT'))
p(lambda: config.items('nope'))
p(lambda: config.options('nope'))

config.add_section('new')
config.set('new', 'Key', 'Value')
config['other'] = {'a': 1, 'b': True, 'c': 'x\ny'}
config['new']['extra'] = 'e'
print(config.remove_option('new', 'key'), config.remove_option('new', 'key'), config.remove_section('topsecret.server.example'),
      config.remove_section('nope'))
del config['forge.example']
out = io.StringIO()
config.write(out)
print(out.getvalue())

with open('lib_cfg_tmp.ini', 'w') as f:
    config.write(f, space_around_delimiters=False)
again = ConfigParser()
print(again.read(['lib_cfg_tmp.ini', 'lib_cfg_missing.ini']))
print(again.sections(), dict(again['other']))
with open('lib_cfg_tmp.ini') as f:
    third = ConfigParser()
    third.read_file(f)
print(third.getboolean('other', 'b'))
os.remove('lib_cfg_tmp.ini')

p(lambda: ConfigParser().read_string('x = 1\n'))
p(lambda: ConfigParser().read_string('[a]\n[a]\n'))
p(lambda: ConfigParser().read_string('[a]\nx=1\nX=2\n'))
p(lambda: ConfigParser().read_string('[a]\njunk\n'))
ok = ConfigParser(strict=False)
ok.read_string('[a]\nx=1\nx=2\n[a]\ny=3')
print(dict(ok['a']))
nv = ConfigParser(allow_no_value=True, inline_comment_prefixes=('#',))
nv.read_string('[m]\nskip-name\nk = v # note\n')
print(list(nv['m'].items()))
bad = ConfigParser()
bad.read_string('[a]\nx = %(nope)s\ny = %z\n')
p(lambda: bad.get('a', 'x'))
p(lambda: bad.get('a', 'y'))
ex = ConfigParser(interpolation=ExtendedInterpolation())
ex.read_string('[paths]\nhome = /h\n[app]\ndir = ${paths:home}/app\nlog = ${dir}/log\ncost = $$5\n')
print(ex['app']['dir'], ex['app']['log'], ex['app']['cost'])
raw = configparser.RawConfigParser()
raw.read_dict({'s': {'k': '%(x)s', 'n': 1}})
raw.set('s', 'num', 5)
print(raw.get('s', 'k'), raw.get('s', 'num'), raw.items('s'))


class CaseParser(ConfigParser):
    def optionxform(self, s):
        return s


cp = CaseParser(defaults={'Base': 'b'}, interpolation=None)
cp.read_string('[S]\nMixedCase = %(Base)s\n')
print(dict(cp['S']))
conv = ConfigParser(converters={'list': lambda s: [x.strip() for x in s.split(',')]})
conv.read_string('[c]\nitems = a, b ,c\n')
print(conv.getlist('c', 'items'), conv['c'].getlist('items'))
