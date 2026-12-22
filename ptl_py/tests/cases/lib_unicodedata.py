import unicodedata


def p(f):
    try:
        print(repr(f()))
    except BaseException as e:
        print('!', type(e).__name__, e)


def slug(text):
    plain = unicodedata.normalize('NFKD', text).encode('ascii', 'ignore').decode()
    return '-'.join(plain.lower().split())


def strip_accents(text):
    return ''.join(c for c in unicodedata.normalize('NFD', text) if unicodedata.category(c) != 'Mn')


print(slug('Crème Brûlée à la Mode №5'), strip_accents('ÀÉÎÕÜ çñ Ελληνικά Ёж Việt Nam'))
print(slug('ﬁancée ½ ① Ｗｉｄｅ 𝐛𝐨𝐥𝐝 ™ …'))
words = ['é', 'e\u0301', 'ệ', 'e\u0302\u0323', 'e\u0323\u0302', 'Å', '\u212b', '한글', 'ﾊﾟﾊﾞ', 'ぱば', '≠', 'a\u0338\u0301', 'ǅ']
for w in words:
    print(ascii(w), [ascii(unicodedata.normalize(f, w)) for f in ('NFC', 'NFD', 'NFKC', 'NFKD')],
          unicodedata.is_normalized('NFC', w))
sample = 'aZ5 _-(){}[]«»“”.,;:!?+<=>$€^`|~©®°±½²µ\t\n\x00\xad\u2003\u200b\u2028中あアЖω→∑√✓★🎉🔥\u0301\ue000Ⅻ'
for c in sample:
    print(ascii(c), unicodedata.category(c), unicodedata.east_asian_width(c), unicodedata.combining(c),
          unicodedata.name(c, '?'))
for c in 'AéüÇßøĐłŒŸΩάЙёґ中한€•—–’':
    n = unicodedata.name(c)
    print(n, unicodedata.lookup(n) == c)
print(unicodedata.lookup('latin small letter a'), unicodedata.lookup('GREEK SMALL LETTER PI'),
      ascii(unicodedata.lookup('EM DASH')), unicodedata.lookup('CJK UNIFIED IDEOGRAPH-4E2D'),
      unicodedata.lookup('HANGUL SYLLABLE HAN'))
print([unicodedata.east_asian_width(c) for c in 'a中Ａｱé\x07'])
print(sum(2 if unicodedata.east_asian_width(c) in 'WF' else 1 for c in 'ab中文🎉'))
print(unicodedata.decimal('7'), unicodedata.decimal('٣'), unicodedata.digit('²'), unicodedata.numeric('½'),
      unicodedata.numeric('Ⅻ'), unicodedata.numeric('⅔'), unicodedata.decimal('x', -1))
p(lambda: unicodedata.category('ab'))
p(lambda: unicodedata.category(1))
p(lambda: unicodedata.name(''))
p(lambda: unicodedata.name('\x00'))
p(lambda: unicodedata.lookup('nope'))
p(lambda: unicodedata.normalize('x', 'é'))
p(lambda: unicodedata.normalize('NFC', b'a'))
p(lambda: unicodedata.decimal('a'))
p(lambda: unicodedata.numeric('a'))
p(lambda: unicodedata.digit('a'))
print(unicodedata.unidata_version)
