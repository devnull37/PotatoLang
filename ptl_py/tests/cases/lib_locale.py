import locale


def p(f):
    try:
        print(repr(f()))
    except BaseException as e:
        print('!', type(e).__name__, e)


def show():
    conv = locale.localeconv()
    for key, value in sorted(conv.items()):
        if 'grouping' in key:
            value = value[:1]
        print(key, repr(value), end='; ')
    print()
    p(lambda: locale.format_string('%d', 1234567, grouping=True))
    p(lambda: locale.format_string('%.3f|%10.1f|%-10.1f|%d', (-1234567.5, 4321.0, 4321.0, -12), grouping=True))
    p(lambda: locale.format_string('%10d|%-10d|%05d|%+d', (1234567, 1234, 42, 1000), grouping=True))
    p(lambda: locale.format_string('%s and %% and %x', ('a', 255), True))
    p(lambda: locale.format_string('%(n)d items', {'n': 1000000}, grouping=True))
    p(lambda: locale.format_string('%*d', (8, 1234), grouping=True))
    p(lambda: locale.format_string('%.2f', 1e6))
    p(lambda: locale.currency(1234567.891))
    p(lambda: locale.currency(-1234.5, grouping=True))
    p(lambda: locale.currency(0.5, symbol=False))
    p(lambda: locale.currency(99, international=True, grouping=True))
    p(lambda: locale.str(1234.5))
    p(lambda: locale.atof('1,234.5') if conv['thousands_sep'] else locale.atof('1234.5'))
    p(lambda: locale.atoi('1,000') if conv['thousands_sep'] else locale.atoi('1000'))


p(lambda: locale.setlocale(locale.LC_ALL, 'C'))
p(locale.getlocale)
show()
for name in ['en_US.UTF-8', 'en_US.utf8', 'C.UTF-8', 'POSIX', 'xx_XX.bogus', '']:
    p(lambda: locale.setlocale(locale.LC_ALL, name))
    p(locale.getlocale)
locale.setlocale(locale.LC_ALL, 'en_US.UTF-8')
show()
saved = locale.setlocale(locale.LC_ALL)
locale.setlocale(locale.LC_NUMERIC, 'C')
print(locale.format_string('%d', 1000, True), locale.currency(1000, grouping=True),
      locale.setlocale(locale.LC_NUMERIC), locale.setlocale(locale.LC_MONETARY))
locale.setlocale(locale.LC_ALL, saved)
print(locale.format_string('%d', 1000, True), locale.getpreferredencoding(), locale.strcoll('a', 'b') < 0,
      sorted(['b', 'a'], key=locale.strxfrm), locale.LC_ALL, locale.LC_NUMERIC)
