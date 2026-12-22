"""Command line option parsing in the style of C `getopt`."""

__all__ = ['GetoptError', 'error', 'getopt', 'gnu_getopt']


class GetoptError(Exception):
    opt = ''
    msg = ''

    def __init__(self, msg, opt=''):
        self.msg = msg
        self.opt = opt
        super().__init__(msg, opt)

    def __str__(self):
        return self.msg


error = GetoptError


def _long(opts, text, longopts, args):
    name, eq, value = text.partition('=')
    if name in longopts:
        match = name
    elif name + '=' in longopts:
        match = name + '='
    else:
        possible = [o for o in longopts if o.startswith(name)]
        if not possible:
            raise GetoptError('option --%s not recognized' % name, name)
        unique = [o for o in possible if o.rstrip('=') == name]
        if not unique and len(possible) > 1:
            raise GetoptError('option --%s not a unique prefix' % name, name)
        match = unique[0] if unique else possible[0]
    wants = match.endswith('=')
    name = match.rstrip('=')
    if wants:
        if not eq:
            if not args:
                raise GetoptError('option --%s requires argument' % name, name)
            value, args = args[0], args[1:]
    elif eq:
        raise GetoptError('option --%s must not have an argument' % name, name)
    opts.append(('--' + name, value))
    return args


def _short(opts, text, shortopts, args):
    while text:
        letter, text = text[0], text[1:]
        at = shortopts.find(letter)
        if letter == ':' or at < 0:
            raise GetoptError('option -%s not recognized' % letter, letter)
        value = ''
        if shortopts[at + 1:at + 2] == ':':
            if not text:
                if not args:
                    raise GetoptError('option -%s requires argument' % letter, letter)
                text, args = args[0], args[1:]
            value, text = text, ''
        opts.append(('-' + letter, value))
    return args


def getopt(args, shortopts, longopts=[]):
    """Options before the first other argument, and the rest."""
    longopts = [longopts] if isinstance(longopts, str) else list(longopts)
    opts = []
    args = list(args)
    while args and args[0].startswith('-') and args[0] != '-':
        arg, args = args[0], args[1:]
        if arg == '--':
            break
        if arg.startswith('--'):
            args = _long(opts, arg[2:], longopts, args)
        else:
            args = _short(opts, arg[1:], shortopts, args)
    return opts, args


def gnu_getopt(args, shortopts, longopts=[]):
    """Like `getopt`, but options and other arguments may be mixed."""
    longopts = [longopts] if isinstance(longopts, str) else list(longopts)
    stop = shortopts.startswith('+')
    if stop:
        shortopts = shortopts[1:]
    opts, rest = [], []
    args = list(args)
    while args:
        arg, args = args[0], args[1:]
        if arg == '--':
            rest.extend(args)
            break
        if arg.startswith('--'):
            args = _long(opts, arg[2:], longopts, args)
        elif arg.startswith('-') and arg != '-':
            args = _short(opts, arg[1:], shortopts, args)
        elif stop:
            rest.append(arg)
            rest.extend(args)
            break
        else:
            rest.append(arg)
    return opts, rest
