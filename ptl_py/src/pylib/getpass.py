"""There is no terminal and no account: a fixed user name, no passwords."""


class GetPassWarning(UserWarning):
    pass


def getuser():
    return 'user'


def getpass(prompt='Password: ', stream=None):
    raise PermissionError('getpass: there is no terminal in the sandbox; use input()')
