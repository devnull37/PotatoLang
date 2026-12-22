import getpass

name = getpass.getuser()
print(type(name).__name__, len(name) > 0)
print(issubclass(getpass.GetPassWarning, UserWarning), callable(getpass.getpass))
