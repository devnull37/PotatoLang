import platform
import getpass

print(platform.system(), platform.machine(), platform.python_implementation())
v = platform.python_version()
print(v.startswith('3.13.'), platform.python_version_tuple()[:2], len(platform.python_version_tuple()))
print(platform.architecture()[0], platform.uname().system, platform.uname()[4], platform.uname().machine, len(platform.uname()))
print(isinstance(platform.release(), str), isinstance(platform.node(), str), platform.platform().startswith('Linux-'),
      isinstance(platform.processor(), str), platform.libc_ver()[0])
print(isinstance(getpass.getuser(), str), issubclass(getpass.GetPassWarning, UserWarning))
