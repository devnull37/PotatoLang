"""Fixed, neutral answers about the machine."""
from collections import namedtuple

_VERSION = ('3', '13', '0')


def system():
    return 'Linux'


def node():
    return 'sandbox'


def release():
    return '6.1.0'


def version():
    return '#1 SMP'


def machine():
    return 'x86_64'


def processor():
    return ''


def platform(aliased=False, terse=False):
    return 'Linux-6.1.0' if terse else 'Linux-6.1.0-x86_64-with-glibc2.36'


def architecture(executable=None, bits='', linkage=''):
    return ('64bit', 'ELF')


def python_version():
    return '.'.join(_VERSION)


def python_version_tuple():
    return _VERSION


def python_implementation():
    return 'CPython'


def python_compiler():
    return 'PotatoLang'


def python_build():
    return ('main', '')


def python_branch():
    return ''


def python_revision():
    return ''


class uname_result(namedtuple('uname_result', 'system node release version machine processor')):
    def __repr__(self):
        return (f'uname_result(system={self.system!r}, node={self.node!r}, release={self.release!r}, '
                f'version={self.version!r}, machine={self.machine!r})')


def uname():
    return uname_result(system(), node(), release(), version(), machine(), processor())


def libc_ver(executable=None, lib='', version='', chunksize=16384):
    return ('glibc', '2.36')


def mac_ver(release='', versioninfo=('', '', ''), machine=''):
    return (release, versioninfo, machine)


def win32_ver(release='', version='', csd='', ptype=''):
    return (release, version, csd, ptype)


def system_alias(system, release, version):
    return (system, release, version)


def freedesktop_os_release():
    raise OSError(2, 'No such file or directory', '/etc/os-release')
