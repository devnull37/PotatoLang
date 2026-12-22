"""Command-line option parsing with CPython-style help and errors."""

import sys
import re
import textwrap

__all__ = ['ArgumentParser', 'ArgumentError', 'ArgumentTypeError', 'BooleanOptionalAction',
           'FileType', 'HelpFormatter', 'ArgumentDefaultsHelpFormatter',
           'RawDescriptionHelpFormatter', 'RawTextHelpFormatter', 'MetavarTypeHelpFormatter',
           'Namespace', 'Action', 'ONE_OR_MORE', 'OPTIONAL', 'PARSER', 'REMAINDER', 'SUPPRESS',
           'ZERO_OR_MORE']

SUPPRESS = '==SUPPRESS=='
OPTIONAL = '?'
ZERO_OR_MORE = '*'
ONE_OR_MORE = '+'
PARSER = 'A...'
REMAINDER = '...'
_EXTRAS = '_unrecognized_args'
_NEGATIVE = r'^-\d+$|^-\d*\.\d+$'


class Namespace:
    def __init__(self, **kwargs):
        for name, value in kwargs.items():
            setattr(self, name, value)

    def __repr__(self):
        shown, other = [], {}
        for name, value in self.__dict__.items():
            if name.isidentifier():
                shown.append('%s=%r' % (name, value))
            else:
                other[name] = value
        if other:
            shown.append('**%s' % repr(other))
        return '%s(%s)' % (type(self).__name__, ', '.join(shown))

    def __eq__(self, other):
        if not isinstance(other, Namespace):
            return NotImplemented
        return vars(self) == vars(other)

    def __contains__(self, key):
        return key in self.__dict__


def _action_name(action):
    if action is None:
        return None
    if action.option_strings:
        return '/'.join(action.option_strings)
    if action.metavar not in (None, SUPPRESS):
        if isinstance(action.metavar, tuple):
            return ', '.join(action.metavar)
        return action.metavar
    if action.dest not in (None, SUPPRESS):
        return action.dest
    if action.choices:
        return '{' + ','.join(action.choices) + '}'
    return None


class ArgumentError(Exception):
    def __init__(self, argument, message):
        self.argument_name = _action_name(argument)
        self.message = message

    def __str__(self):
        if self.argument_name is None:
            return self.message
        return 'argument %s: %s' % (self.argument_name, self.message)


class ArgumentTypeError(Exception):
    pass


class Action:
    def __init__(self, option_strings, dest, nargs=None, const=None, default=None, type=None,
                 choices=None, required=False, help=None, metavar=None, deprecated=False):
        self.option_strings = option_strings
        self.dest = dest
        self.nargs = nargs
        self.const = const
        self.default = default
        self.type = type
        self.choices = choices
        self.required = required
        self.help = help
        self.metavar = metavar
        self.deprecated = deprecated

    def __repr__(self):
        names = ('option_strings', 'dest', 'nargs', 'const', 'default', 'type', 'choices',
                 'required', 'help', 'metavar')
        return '%s(%s)' % (type(self).__name__,
                           ', '.join('%s=%r' % (n, getattr(self, n)) for n in names))

    def format_usage(self):
        return self.option_strings[0]

    def __call__(self, parser, namespace, values, option_string=None):
        raise NotImplementedError('.__call__() not defined')


def _copy_items(items):
    if items is None:
        return []
    if type(items) is list:
        return items[:]
    copy = getattr(items, 'copy', None)
    return items if copy is None else copy()


class _StoreAction(Action):
    def __init__(self, option_strings, dest, **kwargs):
        if kwargs.get('nargs') == 0:
            raise ValueError('nargs for store actions must be != 0; if you have nothing to store, '
                             'actions such as store true or store const may be more appropriate')
        if kwargs.get('const') is not None and kwargs.get('nargs') != OPTIONAL:
            raise ValueError('nargs must be %r to supply const' % OPTIONAL)
        super().__init__(option_strings, dest, **kwargs)

    def __call__(self, parser, namespace, values, option_string=None):
        setattr(namespace, self.dest, values)


class _StoreConstAction(Action):
    def __init__(self, option_strings, dest, const=None, default=None, required=False,
                 help=None, metavar=None, deprecated=False):
        super().__init__(option_strings, dest, nargs=0, const=const, default=default,
                         required=required, help=help, deprecated=deprecated)

    def __call__(self, parser, namespace, values, option_string=None):
        setattr(namespace, self.dest, self.const)


class _StoreTrueAction(_StoreConstAction):
    def __init__(self, option_strings, dest, default=False, required=False, help=None,
                 deprecated=False):
        super().__init__(option_strings, dest, const=True, default=default, required=required,
                         help=help, deprecated=deprecated)


class _StoreFalseAction(_StoreConstAction):
    def __init__(self, option_strings, dest, default=True, required=False, help=None,
                 deprecated=False):
        super().__init__(option_strings, dest, const=False, default=default, required=required,
                         help=help, deprecated=deprecated)


class _AppendAction(_StoreAction):
    def __call__(self, parser, namespace, values, option_string=None):
        items = _copy_items(getattr(namespace, self.dest, None))
        items.append(values)
        setattr(namespace, self.dest, items)


class _ExtendAction(_StoreAction):
    def __init__(self, option_strings, dest, nargs=ONE_OR_MORE, **kwargs):
        super().__init__(option_strings, dest, nargs=nargs, **kwargs)

    def __call__(self, parser, namespace, values, option_string=None):
        items = _copy_items(getattr(namespace, self.dest, None))
        items.extend(values)
        setattr(namespace, self.dest, items)


class _AppendConstAction(_StoreConstAction):
    def __call__(self, parser, namespace, values, option_string=None):
        items = _copy_items(getattr(namespace, self.dest, None))
        items.append(self.const)
        setattr(namespace, self.dest, items)


class _CountAction(Action):
    def __init__(self, option_strings, dest, default=None, required=False, help=None,
                 deprecated=False):
        super().__init__(option_strings, dest, nargs=0, default=default, required=required,
                         help=help, deprecated=deprecated)

    def __call__(self, parser, namespace, values, option_string=None):
        count = getattr(namespace, self.dest, None)
        setattr(namespace, self.dest, (0 if count is None else count) + 1)


class _HelpAction(Action):
    def __init__(self, option_strings, dest=SUPPRESS, default=SUPPRESS, help=None,
                 deprecated=False):
        super().__init__(option_strings, dest, nargs=0, default=default, help=help,
                         deprecated=deprecated)

    def __call__(self, parser, namespace, values, option_string=None):
        parser.print_help()
        parser.exit()


class _VersionAction(Action):
    def __init__(self, option_strings, version=None, dest=SUPPRESS, default=SUPPRESS,
                 help="show program's version number and exit", deprecated=False):
        super().__init__(option_strings, dest, nargs=0, default=default, help=help)
        self.version = version

    def __call__(self, parser, namespace, values, option_string=None):
        version = parser.version if self.version is None else self.version
        formatter = parser._get_formatter()
        formatter.add_text(version)
        parser._print_message(formatter.format_help(), sys.stdout)
        parser.exit()


class BooleanOptionalAction(Action):
    def __init__(self, option_strings, dest, default=None, required=False, help=None,
                 deprecated=False):
        names = []
        for name in option_strings:
            names.append(name)
            if name.startswith('--'):
                if name.startswith('--no-'):
                    raise ValueError('invalid option name %r for BooleanOptionalAction' % name)
                names.append('--no-' + name[2:])
        super().__init__(names, dest, nargs=0, default=default, required=required, help=help,
                         deprecated=deprecated)

    def __call__(self, parser, namespace, values, option_string=None):
        if option_string in self.option_strings:
            setattr(namespace, self.dest, not option_string.startswith('--no-'))

    def format_usage(self):
        return ' | '.join(self.option_strings)


class _ChoiceHelp(Action):
    def __init__(self, name, aliases, help):
        metavar = name
        if aliases:
            metavar += ' (%s)' % ', '.join(aliases)
        super().__init__([], name, help=help, metavar=metavar)


class _SubParsersAction(Action):
    def __init__(self, option_strings, prog, parser_class, dest=SUPPRESS, required=False,
                 help=None, metavar=None):
        self._prog_prefix = prog
        self._parser_class = parser_class
        self._name_parser_map = {}
        self._choices_actions = []
        super().__init__(option_strings, dest, nargs=PARSER, choices=self._name_parser_map,
                         required=required, help=help, metavar=metavar)

    def add_parser(self, name, *, aliases=(), **kwargs):
        if kwargs.get('prog') is None:
            kwargs['prog'] = '%s %s' % (self._prog_prefix, name)
        if name in self._name_parser_map:
            raise ValueError('conflicting subparser: %s' % name)
        for alias in aliases:
            if alias in self._name_parser_map:
                raise ValueError('conflicting subparser alias: %s' % alias)
        kwargs.pop('deprecated', None)
        if 'help' in kwargs:
            self._choices_actions.append(_ChoiceHelp(name, aliases, kwargs.pop('help')))
        parser = self._parser_class(**kwargs)
        self._name_parser_map[name] = parser
        for alias in aliases:
            self._name_parser_map[alias] = parser
        return parser

    def _get_subactions(self):
        return self._choices_actions

    def __call__(self, parser, namespace, values, option_string=None):
        name = values[0]
        if self.dest is not SUPPRESS:
            setattr(namespace, self.dest, name)
        subparser = self._name_parser_map.get(name)
        if subparser is None:
            raise ArgumentError(self, 'unknown parser %r (choices: %s)'
                                % (name, ', '.join(self._name_parser_map)))
        parsed, extras = subparser.parse_known_args(values[1:], None)
        for key, value in vars(parsed).items():
            setattr(namespace, key, value)
        if extras:
            vars(namespace).setdefault(_EXTRAS, [])
            getattr(namespace, _EXTRAS).extend(extras)


class FileType:
    def __init__(self, mode='r', bufsize=-1, encoding=None, errors=None):
        self._mode = mode
        self._encoding = encoding

    def __call__(self, string):
        if string == '-':
            if 'r' in self._mode:
                return sys.stdin.buffer if 'b' in self._mode else sys.stdin
            return sys.stdout.buffer if 'b' in self._mode else sys.stdout
        try:
            if self._encoding is None:
                return open(string, self._mode)
            return open(string, self._mode, encoding=self._encoding)
        except OSError as error:
            raise ArgumentTypeError("can't open '%s': %s" % (string, error))


class _Section:
    def __init__(self, formatter, parent, heading=None):
        self.formatter = formatter
        self.parent = parent
        self.heading = heading
        self.items = []

    def format_help(self):
        formatter = self.formatter
        if self.parent is not None:
            formatter._current_indent += 2
        body = ''.join([func(*args) for func, args in self.items])
        if self.parent is not None:
            formatter._current_indent -= 2
        if not body:
            return ''
        heading = ''
        if self.heading is not SUPPRESS and self.heading is not None:
            heading = '%*s%s:\n' % (formatter._current_indent, '', self.heading)
        return ''.join(['\n', heading, body, '\n'])


class HelpFormatter:
    def __init__(self, prog, indent_increment=2, max_help_position=24, width=None):
        if width is None:
            width = 78
        self._prog = prog
        self._indent_increment = indent_increment
        self._width = width
        self._max_help_position = min(max_help_position,
                                      max(width - 20, indent_increment * 2))
        self._current_indent = 0
        self._action_max_length = 0
        self._root_section = self._current_section = _Section(self, None)

    def start_section(self, heading):
        self._current_indent += self._indent_increment
        section = _Section(self, self._current_section, heading)
        self._current_section.items.append((section.format_help, ()))
        self._current_section = section

    def end_section(self):
        self._current_section = self._current_section.parent
        self._current_indent -= self._indent_increment

    def _add_item(self, func, args):
        self._current_section.items.append((func, args))

    def add_text(self, text):
        if text is not SUPPRESS and text is not None:
            self._add_item(self._format_text, (text,))

    def add_usage(self, usage, actions, groups, prefix=None):
        if usage is not SUPPRESS:
            self._add_item(self._format_usage, (usage, actions, groups, prefix))

    def add_argument(self, action):
        if action.help is SUPPRESS:
            return
        longest = len(self._invocation(action)) + self._current_indent
        for sub in getattr(action, '_get_subactions', list)():
            longest = max(longest, len(self._invocation(sub))
                          + self._current_indent + self._indent_increment)
        self._action_max_length = max(self._action_max_length, longest)
        self._add_item(self._format_action, (action,))

    def add_arguments(self, actions):
        for action in actions:
            self.add_argument(action)

    def format_help(self):
        text = self._root_section.format_help()
        if text:
            text = re.sub(r'\n\n\n+', '\n\n', text).strip('\n') + '\n'
        return text

    def _format_usage(self, usage, actions, groups, prefix):
        if prefix is None:
            prefix = 'usage: '
        if usage is not None:
            usage = usage % dict(prog=self._prog)
        elif not actions:
            usage = '%s' % self._prog
        else:
            prog = '%s' % self._prog
            optionals = [a for a in actions if a.option_strings]
            positionals = [a for a in actions if not a.option_strings]
            body = ' '.join(self._usage_parts(optionals + positionals, groups))
            usage = ' '.join([s for s in (prog, body) if s])
            text_width = self._width - self._current_indent
            if len(prefix) + len(usage) > text_width:
                opts = self._usage_parts(optionals, groups)
                pos = self._usage_parts(positionals, groups)

                def wrap(parts, indent, first=None):
                    lines, line = [], []
                    margin = len(indent)
                    length = (len(first) if first is not None else margin) - 1
                    for part in parts:
                        if length + 1 + len(part) > text_width and line:
                            lines.append(indent + ' '.join(line))
                            line = []
                            length = margin - 1
                        line.append(part)
                        length += len(part) + 1
                    if line:
                        lines.append(indent + ' '.join(line))
                    if first is not None and lines:
                        lines[0] = lines[0][margin:]
                    return lines

                if len(prefix) + len(prog) <= 0.75 * text_width:
                    indent = ' ' * (len(prefix) + len(prog) + 1)
                    if opts:
                        lines = wrap([prog] + opts, indent, prefix)
                        lines.extend(wrap(pos, indent))
                    elif pos:
                        lines = wrap([prog] + pos, indent, prefix)
                    else:
                        lines = [prog]
                else:
                    indent = ' ' * len(prefix)
                    lines = wrap(opts + pos, indent)
                    if len(lines) > 1:
                        lines = wrap(opts, indent) + wrap(pos, indent)
                    lines = [prog] + lines
                usage = '\n'.join(lines)
        return '%s%s\n\n' % (prefix, usage)

    def _usage_parts(self, actions, groups):
        grouped, spans = [], []
        for group in groups:
            members = group._group_actions
            if not members or members[0] not in actions:
                continue
            start = actions.index(members[0])
            end = start + len(members)
            if actions[start:end] == members:
                grouped.extend(members)
                spans.append((group.required, start, end))
        parts = []
        for action in actions:
            if action.help is SUPPRESS:
                parts.append(None)
                continue
            if not action.option_strings:
                part = self._format_args(action, self._positional_metavar(action))
                if action in grouped and part[:1] == '[' and part[-1:] == ']':
                    part = part[1:-1]
            else:
                if action.nargs == 0:
                    part = action.format_usage()
                else:
                    args = self._format_args(action, self._optional_metavar(action))
                    part = '%s %s' % (action.option_strings[0], args)
                if not action.required and action not in grouped:
                    part = '[%s]' % part
            parts.append(part)
        for required, start, end in spans:
            shown = [i for i in range(start, end) if parts[i] is not None]
            if not shown:
                continue
            for index in shown[:-1]:
                parts[index] += ' |'
            if not required or len(shown) > 1:
                parts[shown[0]] = ('(' if required else '[') + parts[shown[0]]
                parts[shown[-1]] += ')' if required else ']'
        return [p for p in parts if p]

    def _format_text(self, text):
        if '%(prog)' in text:
            text = text % dict(prog=self._prog)
        width = max(self._width - self._current_indent, 11)
        return self._fill_text(text, width, ' ' * self._current_indent) + '\n\n'

    def _format_action(self, action):
        position = min(self._action_max_length + 2, self._max_help_position)
        help_width = max(self._width - position, 11)
        room = position - self._current_indent - 2
        header = self._invocation(action)
        indent_first = 0
        if not action.help:
            parts = ['%*s%s\n' % (self._current_indent, '', header)]
        elif len(header) <= room:
            parts = ['%*s%-*s  ' % (self._current_indent, '', room, header)]
        else:
            parts = ['%*s%s\n' % (self._current_indent, '', header)]
            indent_first = position
        if action.help and action.help.strip():
            text = self._expand_help(action)
            if text:
                lines = self._split_lines(text, help_width)
                parts.append('%*s%s\n' % (indent_first, '', lines[0]))
                for line in lines[1:]:
                    parts.append('%*s%s\n' % (position, '', line))
        elif not parts[-1].endswith('\n'):
            parts.append('\n')
        get_subactions = getattr(action, '_get_subactions', None)
        if get_subactions is not None:
            self._current_indent += self._indent_increment
            for sub in get_subactions():
                parts.append(self._format_action(sub))
            self._current_indent -= self._indent_increment
        return ''.join(parts)

    def _invocation(self, action):
        if not action.option_strings:
            return ' '.join(self._metavar(action, self._positional_metavar(action), 1))
        if action.nargs == 0:
            return ', '.join(action.option_strings)
        args = self._format_args(action, self._optional_metavar(action))
        return ', '.join(action.option_strings) + ' ' + args

    def _metavar(self, action, default, count):
        if action.metavar is not None:
            result = action.metavar
        elif action.choices is not None:
            result = '{%s}' % ','.join(str(c) for c in action.choices)
        else:
            result = default
        if isinstance(result, tuple):
            return result
        return (result,) * count

    def _format_args(self, action, default):
        nargs = action.nargs
        if nargs is None:
            return '%s' % self._metavar(action, default, 1)
        if nargs == OPTIONAL:
            return '[%s]' % self._metavar(action, default, 1)
        if nargs == ZERO_OR_MORE:
            metavar = self._metavar(action, default, 1)
            if len(metavar) == 2:
                return '[%s [%s ...]]' % metavar
            return '[%s ...]' % metavar
        if nargs == ONE_OR_MORE:
            return '%s [%s ...]' % self._metavar(action, default, 2)
        if nargs == REMAINDER:
            return '...'
        if nargs == PARSER:
            return '%s ...' % self._metavar(action, default, 1)
        if nargs == SUPPRESS:
            return ''
        try:
            template = ' '.join(['%s' for _ in range(nargs)])
        except TypeError:
            raise ValueError('invalid nargs value')
        return template % self._metavar(action, default, nargs)

    def _expand_help(self, action):
        params = dict(vars(action), prog=self._prog)
        for name in list(params):
            value = params[name]
            if value is SUPPRESS:
                del params[name]
            elif hasattr(value, '__name__'):
                params[name] = value.__name__
        if params.get('choices') is not None:
            params['choices'] = ', '.join(map(str, params['choices']))
        return self._help_string(action) % params

    def _split_lines(self, text, width):
        return textwrap.wrap(re.sub(r'\s+', ' ', text).strip(), width)

    def _fill_text(self, text, width, indent):
        text = re.sub(r'\s+', ' ', text).strip()
        return textwrap.fill(text, width, initial_indent=indent, subsequent_indent=indent)

    def _help_string(self, action):
        return action.help

    def _optional_metavar(self, action):
        return action.dest.upper()

    def _positional_metavar(self, action):
        return action.dest


class RawDescriptionHelpFormatter(HelpFormatter):
    def _fill_text(self, text, width, indent):
        return ''.join(indent + line for line in text.splitlines(keepends=True))


class RawTextHelpFormatter(RawDescriptionHelpFormatter):
    def _split_lines(self, text, width):
        return text.splitlines()


class ArgumentDefaultsHelpFormatter(HelpFormatter):
    def _help_string(self, action):
        text = action.help or ''
        if '%(default)' not in text and action.default is not SUPPRESS:
            if action.option_strings or action.nargs in (OPTIONAL, ZERO_OR_MORE):
                text += ' (default: %(default)s)'
        return text


class MetavarTypeHelpFormatter(HelpFormatter):
    def _optional_metavar(self, action):
        return action.type.__name__

    def _positional_metavar(self, action):
        return action.type.__name__


_ACTIONS = {None: _StoreAction, 'store': _StoreAction, 'store_const': _StoreConstAction,
            'store_true': _StoreTrueAction, 'store_false': _StoreFalseAction,
            'append': _AppendAction, 'append_const': _AppendConstAction, 'count': _CountAction,
            'help': _HelpAction, 'version': _VersionAction, 'parsers': _SubParsersAction,
            'extend': _ExtendAction}


class _Container:
    def add_argument(self, *args, **kwargs):
        parser = self._parser
        chars = parser.prefix_chars
        if not args or len(args) == 1 and args[0][0] not in chars:
            if args and 'dest' in kwargs:
                raise ValueError('dest supplied twice for positional argument, '
                                 'did you mean metavar?')
            if 'required' in kwargs:
                raise TypeError("'required' is an invalid argument for positionals")
            if args:
                kwargs['dest'] = args[0]
            if kwargs.get('nargs') not in (OPTIONAL, ZERO_OR_MORE, REMAINDER, SUPPRESS, 0):
                kwargs['required'] = True
            kwargs['option_strings'] = []
        else:
            names, long_names = [], []
            for name in args:
                if name[0] not in chars:
                    raise ValueError('invalid option string %r: must start with a character %r'
                                     % (name, chars))
                names.append(name)
                if len(name) > 1 and name[1] in chars:
                    long_names.append(name)
            dest = kwargs.pop('dest', None)
            if dest is None:
                source = long_names[0] if long_names else names[0]
                dest = source.lstrip(chars)
                if not dest:
                    raise ValueError('dest= is required for options like %r' % source)
                dest = dest.replace('-', '_')
            kwargs['dest'] = dest
            kwargs['option_strings'] = names
        if 'default' not in kwargs:
            dest = kwargs.get('dest')
            if dest in parser._defaults:
                kwargs['default'] = parser._defaults[dest]
            elif parser.argument_default is not None:
                kwargs['default'] = parser.argument_default
        kind = kwargs.pop('action', None)
        factory = _ACTIONS.get(kind, kind) if kind is None or isinstance(kind, str) else kind
        if not callable(factory):
            raise ValueError('unknown action %r' % (factory,))
        action = factory(**kwargs)
        if not action.option_strings and action.nargs == 0:
            raise ValueError('action %r is not valid for positional arguments' % (kind,))
        if action.type is not None and not callable(action.type):
            raise ValueError('%r is not callable' % (action.type,))
        if action.type is FileType:
            raise ValueError('%r is a FileType class object, instance of it must be passed'
                             % (action.type,))
        try:
            parser._get_formatter()._format_args(action, 'X')
        except TypeError:
            raise ValueError('length of metavar tuple does not match nargs')
        return self._add_action(action)

    def add_argument_group(self, *args, **kwargs):
        group = _ArgumentGroup(self._parser, *args, **kwargs)
        self._parser._action_groups.append(group)
        return group

    def add_mutually_exclusive_group(self, **kwargs):
        group = _MutexGroup(self, **kwargs)
        self._parser._mutex_groups.append(group)
        return group

    def _register(self, action):
        parser = self._parser
        options = parser._options
        conflicts = [(name, options[name]) for name in action.option_strings if name in options]
        if conflicts:
            if parser.conflict_handler != 'resolve':
                raise ArgumentError(action, 'conflicting option string%s: %s'
                                    % ('s' if len(conflicts) > 1 else '',
                                       ', '.join([name for name, _ in conflicts])))
            for name, old in conflicts:
                old.option_strings.remove(name)
                options.pop(name, None)
                if not old.option_strings:
                    old.container._group_actions.remove(old)
                    parser._actions.remove(old)
        parser._actions.append(action)
        action.container = self
        for name in action.option_strings:
            options[name] = action
            if re.match(_NEGATIVE, name):
                parser._negative_options = True


class _ArgumentGroup(_Container):
    def __init__(self, parser, title=None, description=None, **kwargs):
        self._parser = parser
        self.title = title
        self.description = description
        self._group_actions = []

    def _add_action(self, action):
        self._register(action)
        self._group_actions.append(action)
        return action


class _MutexGroup(_Container):
    def __init__(self, container, required=False):
        self._parser = container._parser
        self._container = container
        self.required = required
        self._group_actions = []

    def _add_action(self, action):
        if action.required:
            raise ValueError('mutually exclusive arguments must be optional')
        self._container._add_action(action)
        self._group_actions.append(action)
        return action


class ArgumentParser(_Container):
    def __init__(self, prog=None, usage=None, description=None, epilog=None, parents=[],
                 formatter_class=HelpFormatter, prefix_chars='-', fromfile_prefix_chars=None,
                 argument_default=None, conflict_handler='error', add_help=True,
                 allow_abbrev=True, exit_on_error=True):
        if prog is None:
            argv = getattr(sys, 'argv', None)
            prog = argv[0].replace('\\', '/').rsplit('/', 1)[-1] if argv else ''
        self.prog = prog
        self.usage = usage
        self.description = description
        self.epilog = epilog
        self.formatter_class = formatter_class
        self.prefix_chars = prefix_chars
        self.fromfile_prefix_chars = fromfile_prefix_chars
        self.argument_default = argument_default
        self.conflict_handler = conflict_handler
        self.add_help = add_help
        self.allow_abbrev = allow_abbrev
        self.exit_on_error = exit_on_error
        if conflict_handler not in ('error', 'resolve'):
            raise ValueError('invalid conflict_resolution value: %r' % conflict_handler)
        self._parser = self
        self._actions = []
        self._options = {}
        self._defaults = {}
        self._mutex_groups = []
        self._negative_options = False
        self._subparsers = None
        self._action_groups = []
        self._positionals = self.add_argument_group('positional arguments')
        self._optionals = self.add_argument_group('options')
        dash = '-' if '-' in prefix_chars else prefix_chars[0]
        if add_help:
            self.add_argument(dash + 'h', dash * 2 + 'help', action='help', default=SUPPRESS,
                              help='show this help message and exit')
        for parent in parents:
            self._copy_from(parent)

    def __repr__(self):
        return ('%s(prog=%r, usage=%r, description=%r, formatter_class=%r, conflict_handler=%r, '
                'add_help=%r)') % (type(self).__name__, self.prog, self.usage, self.description,
                                   self.formatter_class, self.conflict_handler, self.add_help)

    def _copy_from(self, parent):
        titles = {g.title: g for g in self._action_groups}
        targets = []
        for group in parent._action_groups:
            if group.title not in titles:
                titles[group.title] = self.add_argument_group(group.title, group.description)
            targets.append((group, titles[group.title]))
        mutex = [(g, self.add_mutually_exclusive_group(required=g.required))
                 for g in parent._mutex_groups]
        for action in parent._actions:
            target = self
            for group, mine in targets:
                if action in group._group_actions:
                    target = mine
            target._add_action(action)
            for group, mine in mutex:
                if action in group._group_actions:
                    mine._group_actions.append(action)
        self._defaults.update(parent._defaults)

    def _add_action(self, action):
        group = self._optionals if action.option_strings else self._positionals
        return group._add_action(action)

    def add_subparsers(self, **kwargs):
        if self._subparsers is not None:
            raise ValueError('cannot have multiple subparser arguments')
        kwargs.setdefault('parser_class', type(self))
        if 'title' in kwargs or 'description' in kwargs:
            title = kwargs.pop('title', 'subcommands')
            group = self.add_argument_group(title, kwargs.pop('description', None))
        else:
            group = self._positionals
        self._subparsers = group
        if kwargs.get('prog') is None:
            formatter = self._get_formatter()
            positionals = [a for a in self._actions if not a.option_strings]
            formatter.add_usage(self.usage, positionals, self._mutex_groups, '')
            kwargs['prog'] = formatter.format_help().strip()
        kwargs.pop('action', None)
        action = _SubParsersAction(option_strings=[], **kwargs)
        group._add_action(action)
        return action

    def set_defaults(self, **kwargs):
        self._defaults.update(kwargs)
        for action in self._actions:
            if action.dest in kwargs:
                action.default = kwargs[action.dest]

    def get_default(self, dest):
        for action in self._actions:
            if action.dest == dest and action.default is not None:
                return action.default
        return self._defaults.get(dest)

    def parse_args(self, args=None, namespace=None):
        namespace, extras = self.parse_known_args(args, namespace)
        if extras:
            message = 'unrecognized arguments: %s' % ' '.join(extras)
            if self.exit_on_error:
                self.error(message)
            raise ArgumentError(None, message)
        return namespace

    def parse_known_args(self, args=None, namespace=None):
        args = sys.argv[1:] if args is None else list(args)
        if namespace is None:
            namespace = Namespace()
        for action in self._actions:
            if action.dest is not SUPPRESS and not hasattr(namespace, action.dest):
                if action.default is not SUPPRESS:
                    setattr(namespace, action.dest, action.default)
        for dest in self._defaults:
            if not hasattr(namespace, dest):
                setattr(namespace, dest, self._defaults[dest])
        if self.exit_on_error:
            try:
                extras = self._parse(args, namespace)
            except ArgumentError as error:
                self.error(str(error))
        else:
            extras = self._parse(args, namespace)
        if hasattr(namespace, _EXTRAS):
            extras.extend(getattr(namespace, _EXTRAS))
            delattr(namespace, _EXTRAS)
        return namespace, extras

    def _read_files(self, args):
        result = []
        for arg in args:
            if not arg or arg[0] not in self.fromfile_prefix_chars:
                result.append(arg)
                continue
            try:
                with open(arg[1:]) as handle:
                    lines = []
                    for line in handle.read().splitlines():
                        lines.extend(self.convert_arg_line_to_args(line))
            except OSError as error:
                raise ArgumentError(None, str(error))
            result.extend(self._read_files(lines))
        return result

    def convert_arg_line_to_args(self, arg_line):
        return [arg_line]

    def _classify(self, arg):
        if not arg or arg[0] not in self.prefix_chars:
            return None
        options = self._options
        if arg in options:
            return [(options[arg], arg, None, None)]
        if len(arg) == 1:
            return None
        head, sep, explicit = arg.partition('=')
        if not sep:
            sep = explicit = None
        elif head in options:
            return [(options[head], head, sep, explicit)]
        found = []
        chars = self.prefix_chars
        if arg[1] in chars:
            if self.allow_abbrev:
                for name in options:
                    if name.startswith(head):
                        found.append((options[name], name, sep, explicit))
        else:
            short, rest = arg[:2], arg[2:]
            for name in options:
                if name == short:
                    found.append((options[name], name, '', rest))
                elif self.allow_abbrev and name.startswith(head):
                    found.append((options[name], name, sep, explicit))
        if found:
            return found
        if re.match(_NEGATIVE, arg) and not self._negative_options:
            return None
        if ' ' in arg:
            return None
        return [(None, arg, None, None)]

    def _nargs_pattern(self, action):
        nargs = action.nargs
        option = bool(action.option_strings)
        if nargs is None:
            return '(A)' if option else '(-*A-*)'
        if nargs == OPTIONAL:
            return '(A?)' if option else '(-*A?-*)'
        if nargs == ZERO_OR_MORE:
            return '(A*)' if option else '(-*[A-]*)'
        if nargs == ONE_OR_MORE:
            return '(A+)' if option else '(-*A[A-]*)'
        if nargs == REMAINDER:
            return '([AO]*)' if option else '(.*)'
        if nargs == PARSER:
            return '(A[AO]*)' if option else '(-*A[-AO]*)'
        if nargs == SUPPRESS:
            return '()' if option else '(-*)'
        return '([AO]{%d})' % nargs if option else '((?:-*A){%d}-*)' % nargs

    def _match_argument(self, action, pattern):
        match = re.match(self._nargs_pattern(action), pattern)
        if match is None:
            nargs = action.nargs
            if nargs is None:
                message = 'expected one argument'
            elif nargs == OPTIONAL:
                message = 'expected at most one argument'
            elif nargs == ONE_OR_MORE:
                message = 'expected at least one argument'
            else:
                message = 'expected %s argument%s' % (nargs, '' if nargs == 1 else 's')
            raise ArgumentError(action, message)
        return len(match.group(1))

    def _value(self, action, text):
        convert = action.type
        if convert is None:
            return text
        try:
            return convert(text)
        except ArgumentTypeError as error:
            raise ArgumentError(action, str(error))
        except (TypeError, ValueError):
            name = getattr(convert, '__name__', repr(convert))
            raise ArgumentError(action, 'invalid %s value: %r' % (name, text))

    def _check_value(self, action, value):
        choices = action.choices
        if choices is not None:
            if isinstance(choices, str):
                choices = iter(choices)
            if value not in choices:
                raise ArgumentError(action, 'invalid choice: %r (choose from %s)'
                                    % (str(value), ', '.join(map(str, action.choices))))

    def _values(self, action, strings):
        nargs = action.nargs
        if not strings and nargs == OPTIONAL:
            value = action.const if action.option_strings else action.default
            if isinstance(value, str) and value is not SUPPRESS:
                value = self._value(action, value)
                self._check_value(action, value)
        elif not strings and nargs == ZERO_OR_MORE and not action.option_strings:
            if action.default is not None:
                value = action.default
                self._check_value(action, value)
            else:
                value = strings
        elif len(strings) == 1 and nargs in (None, OPTIONAL):
            value = self._value(action, strings[0])
            self._check_value(action, value)
        elif nargs == REMAINDER:
            value = [self._value(action, s) for s in strings]
        elif nargs == PARSER:
            value = [self._value(action, s) for s in strings]
            self._check_value(action, value[0])
        elif nargs == SUPPRESS:
            value = SUPPRESS
        else:
            value = [self._value(action, s) for s in strings]
            for item in value:
                self._check_value(action, item)
        return value

    def _parse(self, args, namespace):
        if self.fromfile_prefix_chars is not None:
            args = self._read_files(args)
        conflicts = {}
        for group in self._mutex_groups:
            members = group._group_actions
            for index, action in enumerate(members):
                others = conflicts.setdefault(action, [])
                others.extend(members[:index])
                others.extend(members[index + 1:])

        found = {}
        kinds = []
        rest = False
        for index, arg in enumerate(args):
            if rest:
                kinds.append('A')
            elif arg == '--':
                kinds.append('-')
                rest = True
            else:
                option = self._classify(arg)
                if option is None:
                    kinds.append('A')
                else:
                    found[index] = option
                    kinds.append('O')
        pattern = ''.join(kinds)

        seen = []
        explicit_seen = []
        extras = []

        def take(action, strings, option_string=None):
            seen.append(action)
            value = self._values(action, strings)
            if option_string is not None or strings:
                explicit_seen.append(action)
                for other in conflicts.get(action, []):
                    if other in explicit_seen:
                        raise ArgumentError(action, 'not allowed with argument %s'
                                            % _action_name(other))
            if value is not SUPPRESS:
                action(self, namespace, value, option_string)

        def consume_optional(start):
            options = found[start]
            if len(options) > 1:
                names = ', '.join([option[1] for option in options])
                raise ArgumentError(None, 'ambiguous option: %s could match %s'
                                    % (args[start], names))
            action, name, sep, explicit = options[0]
            chars = self.prefix_chars
            pending = []
            while True:
                if action is None:
                    extras.append(args[start])
                    return start + 1
                if explicit is None:
                    begin = start + 1
                    stop = begin + self._match_argument(action, pattern[begin:])
                    pending.append((action, args[begin:stop], name))
                    break
                count = self._match_argument(action, 'A')
                if count == 0 and name[1] not in chars and explicit != '':
                    if sep or explicit[0] in chars:
                        raise ArgumentError(action, 'ignored explicit argument %r' % explicit)
                    pending.append((action, [], name))
                    name = name[0] + explicit[0]
                    if name not in self._options:
                        extras.append(name[0] + explicit)
                        stop = start + 1
                        break
                    action = self._options[name]
                    explicit = explicit[1:]
                    if not explicit:
                        sep = explicit = None
                    elif explicit[0] == '=':
                        sep = '='
                        explicit = explicit[1:]
                    else:
                        sep = ''
                elif count == 1:
                    stop = start + 1
                    pending.append((action, [explicit], name))
                    break
                else:
                    raise ArgumentError(action, 'ignored explicit argument %r' % explicit)
            for item, strings, option_string in pending:
                take(item, strings, option_string)
            return stop

        positionals = [a for a in self._actions if not a.option_strings]

        def consume_positionals(start):
            counts = []
            selected = pattern[start:]
            for size in range(len(positionals), 0, -1):
                regex = ''.join([self._nargs_pattern(a) for a in positionals[:size]])
                match = re.match(regex, selected)
                if match is not None:
                    counts = [len(group) for group in match.groups()]
                    if match.end() < len(selected) and selected[match.end()] == 'O':
                        while counts and not counts[-1]:
                            del counts[-1]
                    break
            for action, count in zip(positionals, counts):
                strings = args[start:start + count]
                if action.nargs == PARSER:
                    if pattern[start:start + 1] == '-':
                        strings.remove('--')
                elif action.nargs != REMAINDER:
                    if pattern.find('-', start, start + count) >= 0:
                        strings.remove('--')
                start += count
                take(action, strings)
            del positionals[:len(counts)]
            return start

        start = 0
        last = max(found) if found else -1
        while start <= last:
            upcoming = start
            while upcoming <= last and upcoming not in found:
                upcoming += 1
            if start != upcoming:
                end = consume_positionals(start)
                if end > start:
                    start = end
                    continue
                start = end
            if start not in found:
                extras.extend(args[start:upcoming])
                start = upcoming
            start = consume_optional(start)
        stop = consume_positionals(start)
        extras.extend(args[stop:])

        missing = []
        for action in self._actions:
            if action not in seen:
                if action.required:
                    missing.append(_action_name(action))
                elif (isinstance(action.default, str) and hasattr(namespace, action.dest)
                      and action.default is getattr(namespace, action.dest)):
                    setattr(namespace, action.dest, self._value(action, action.default))
        if missing:
            raise ArgumentError(None, 'the following arguments are required: %s'
                                % ', '.join(missing))
        for group in self._mutex_groups:
            if group.required:
                for action in group._group_actions:
                    if action in explicit_seen:
                        break
                else:
                    names = [_action_name(a) for a in group._group_actions
                             if a.help is not SUPPRESS]
                    raise ArgumentError(None, 'one of the arguments %s is required'
                                        % ' '.join(names))
        return extras

    def _get_formatter(self):
        return self.formatter_class(prog=self.prog)

    def format_usage(self):
        formatter = self._get_formatter()
        formatter.add_usage(self.usage, self._actions, self._mutex_groups)
        return formatter.format_help()

    def format_help(self):
        formatter = self._get_formatter()
        formatter.add_usage(self.usage, self._actions, self._mutex_groups)
        formatter.add_text(self.description)
        for group in self._action_groups:
            formatter.start_section(group.title)
            formatter.add_text(group.description)
            formatter.add_arguments(group._group_actions)
            formatter.end_section()
        formatter.add_text(self.epilog)
        return formatter.format_help()

    def print_usage(self, file=None):
        self._print_message(self.format_usage(), sys.stdout if file is None else file)

    def print_help(self, file=None):
        self._print_message(self.format_help(), sys.stdout if file is None else file)

    def _print_message(self, message, file=None):
        if message:
            file = sys.stderr if file is None else file
            try:
                file.write(message)
            except (AttributeError, OSError):
                pass

    def exit(self, status=0, message=None):
        if message:
            self._print_message(message, sys.stderr)
        sys.exit(status)

    def error(self, message):
        self.print_usage(sys.stderr)
        self.exit(2, '%s: error: %s\n' % (self.prog, message))
