"""Locales with fixed values: 'C' and en_US. The user's environment is never read."""
import re

CHAR_MAX = 127
LC_CTYPE, LC_NUMERIC, LC_TIME, LC_COLLATE, LC_MONETARY, LC_MESSAGES, LC_ALL = range(7)
_CATEGORIES = ('LC_CTYPE', 'LC_NUMERIC', 'LC_TIME', 'LC_COLLATE', 'LC_MONETARY', 'LC_MESSAGES')
_current = ['en_US.UTF-8', 'C', 'C', 'C', 'C', 'C']


class Error(Exception):
    pass


def _resolve(name):
    if name == '':
        return 'en_US.UTF-8'
    if name in ('C', 'POSIX'):
        return 'C'
    base, _, encoding = name.partition('.')
    if base in ('C', 'en_US') and encoding.lower().replace('-', '') in ('', 'utf8', 'iso88591'):
        return name
    raise Error('unsupported locale setting')


def setlocale(category, locale=None):
    if category not in range(7):
        raise Error('locale query failed' if locale is None else 'unsupported locale setting')
    if locale is None:
        if category != LC_ALL:
            return _current[category]
        if len(set(_current)) == 1:
            return _current[0]
        return ';'.join([f'{key}={value}' for key, value in zip(_CATEGORIES, _current)])
    if isinstance(locale, (tuple, list)):
        language, encoding = locale
        locale = '' if language is None else f'{language}.{encoding}' if encoding else language
    if category == LC_ALL and '=' in locale:
        for part in locale.split(';'):
            key, _, value = part.partition('=')
            if key in _CATEGORIES:
                _current[_CATEGORIES.index(key)] = _resolve(value)
        return setlocale(LC_ALL)
    name = _resolve(locale)
    for i in range(6):
        if category in (i, LC_ALL):
            _current[i] = name
    return name


def getlocale(category=LC_CTYPE):
    if category == LC_ALL:
        raise TypeError('category LC_ALL is not supported')
    name = _current[category]
    if name == 'C':
        return (None, None)
    base, _, encoding = name.partition('.')
    if not encoding:
        return (base, 'ISO8859-1') if base != 'C' else (None, None)
    if encoding.lower().replace('-', '') == 'utf8':
        encoding = 'UTF-8'
    return (base, encoding)


def getpreferredencoding(do_setlocale=True):
    return 'UTF-8'


def getencoding():
    return 'UTF-8'


def getdefaultlocale(envvars=()):
    return (None, None)


def localeconv():
    numeric = _current[LC_NUMERIC].startswith('en_US')
    monetary = _current[LC_MONETARY].startswith('en_US')
    out = {'decimal_point': '.', 'thousands_sep': ',' if numeric else '', 'grouping': [3, 3, 0] if numeric else [],
           'int_curr_symbol': 'USD ' if monetary else '', 'currency_symbol': '$' if monetary else '',
           'mon_decimal_point': '.' if monetary else '', 'mon_thousands_sep': ',' if monetary else '',
           'mon_grouping': [3, 3, 0] if monetary else [], 'positive_sign': '',
           'negative_sign': '-' if monetary else ''}
    for key in ('int_frac_digits', 'frac_digits'):
        out[key] = 2 if monetary else CHAR_MAX
    for key in ('p_cs_precedes', 'p_sep_by_space', 'n_cs_precedes', 'n_sep_by_space', 'p_sign_posn',
                'n_sign_posn'):
        value = 0 if 'space' in key else 1
        out[key] = value if monetary else CHAR_MAX
    return out


def _group(digits, monetary):
    conv = localeconv()
    separator = conv['mon_thousands_sep' if monetary else 'thousands_sep']
    if not separator or not conv['mon_grouping' if monetary else 'grouping']:
        return digits
    sign = ''
    if digits[:1] in ('-', '+'):
        sign, digits = digits[0], digits[1:]
    parts = []
    while len(digits) > 3 and digits[-4].isdigit():
        parts.append(digits[-3:])
        digits = digits[:-3]
    return sign + separator.join([digits] + parts[::-1])


def localize(string, grouping=False, monetary=False):
    conv = localeconv()
    body = string.strip(' ')
    pad = len(string) - len(body)
    whole, dot, fraction = body.partition('.')
    if grouping:
        whole = _group(whole, monetary)
    if dot:
        whole += conv['mon_decimal_point' if monetary else 'decimal_point'] + fraction
    if pad:
        extra = len(whole) - len(body)
        left = len(string) - len(string.lstrip(' '))
        if left:
            whole = ' ' * max(left - extra, 0) + whole + ' ' * (pad - left)
        else:
            whole += ' ' * max(pad - extra, 0)
    return whole


_SPEC = re.compile(r'%(?:\((?P<key>.*?)\))?(?P<modifiers>[-#0-9 +*.hlL]*?)[eEfFgGdiouxXcrsa%]')


def format_string(f, val, grouping=False, monetary=False):
    mapping = hasattr(val, 'keys')
    values = None if mapping else list(val) if isinstance(val, tuple) else [val]
    out = []
    pos = 0
    used = 0
    for match in _SPEC.finditer(f):
        out.append(f[pos:match.start()])
        pos = match.end()
        spec = match.group()
        kind = spec[-1]
        if kind == '%':
            out.append('%')
            continue
        if mapping:
            text = spec % val
        else:
            take = 1 + match.group('modifiers').count('*')
            text = spec % tuple(values[used:used + take])
            used += take
        if kind in 'eEfFgG':
            text = localize(text, grouping, monetary)
        elif kind in 'diu' and grouping:
            body = text.strip(' ')
            grouped = _group(body, monetary)
            extra = len(grouped) - len(body)
            while extra and text.startswith(' '):
                text, extra = text[1:], extra - 1
            while extra and text.endswith(' '):
                text, extra = text[:-1], extra - 1
            text = text.replace(body, grouped)
        out.append(text)
    out.append(f[pos:])
    if not mapping and used < len(values):
        raise TypeError('not all arguments converted during string formatting')
    return ''.join(out)


def currency(val, symbol=True, grouping=False, international=False):
    conv = localeconv()
    digits = conv['int_frac_digits' if international else 'frac_digits']
    if digits == CHAR_MAX:
        raise ValueError("Currency formatting is not possible using the 'C' locale.")
    text = localize(f'{abs(val):.{digits}f}', grouping, monetary=True)
    if symbol:
        text = conv['int_curr_symbol' if international else 'currency_symbol'] + text
    return conv['negative_sign' if val < 0 else 'positive_sign'] + text


def str(val):
    return format_string('%.12g', val)


def delocalize(string):
    conv = localeconv()
    separator = conv['thousands_sep']
    if separator:
        string = string.replace(separator, '')
    return string.replace(conv['decimal_point'], '.')


def atof(string, func=float):
    return func(delocalize(string))


def atoi(string):
    return int(delocalize(string))


def strcoll(a, b):
    return (a > b) - (a < b)


def strxfrm(string):
    return string
