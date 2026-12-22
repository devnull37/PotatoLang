"""HTML escaping and the common character references."""

import re

__all__ = ['escape', 'unescape']


def escape(s, quote=True):
    s = s.replace('&', '&amp;')
    s = s.replace('<', '&lt;')
    s = s.replace('>', '&gt;')
    if quote:
        s = s.replace('"', '&quot;')
        s = s.replace("'", '&#x27;')
    return s


# The names of U+00A0 to U+00FF, in order.
_LATIN1 = (
    'nbsp iexcl cent pound curren yen brvbar sect uml copy ordf laquo not shy reg macr deg plusmn '
    'sup2 sup3 acute micro para middot cedil sup1 ordm raquo frac14 frac12 frac34 iquest Agrave '
    'Aacute Acirc Atilde Auml Aring AElig Ccedil Egrave Eacute Ecirc Euml Igrave Iacute Icirc Iuml '
    'ETH Ntilde Ograve Oacute Ocirc Otilde Ouml times Oslash Ugrave Uacute Ucirc Uuml Yacute THORN '
    'szlig agrave aacute acirc atilde auml aring aelig ccedil egrave eacute ecirc euml igrave '
    'iacute icirc iuml eth ntilde ograve oacute ocirc otilde ouml divide oslash ugrave uacute '
    'ucirc uuml yacute thorn yuml')

_GREEK = ('Alpha Beta Gamma Delta Epsilon Zeta Eta Theta Iota Kappa Lambda Mu Nu Xi Omicron Pi '
          'Rho sigmaf Sigma Tau Upsilon Phi Chi Psi Omega')

_OTHERS = (
    'apos:27 euro:20ac OElig:152 oelig:153 Scaron:160 scaron:161 Yuml:178 fnof:192 circ:2c6 '
    'tilde:2dc ensp:2002 emsp:2003 thinsp:2009 zwnj:200c zwj:200d lrm:200e rlm:200f ndash:2013 '
    'mdash:2014 lsquo:2018 rsquo:2019 sbquo:201a ldquo:201c rdquo:201d bdquo:201e dagger:2020 '
    'Dagger:2021 bull:2022 hellip:2026 permil:2030 prime:2032 Prime:2033 lsaquo:2039 rsaquo:203a '
    'oline:203e frasl:2044 trade:2122 larr:2190 uarr:2191 rarr:2192 darr:2193 harr:2194 '
    'crarr:21b5 lArr:21d0 uArr:21d1 rArr:21d2 dArr:21d3 hArr:21d4 forall:2200 part:2202 '
    'exist:2203 empty:2205 nabla:2207 isin:2208 notin:2209 ni:220b prod:220f sum:2211 minus:2212 '
    'lowast:2217 radic:221a prop:221d infin:221e ang:2220 and:2227 or:2228 cap:2229 cup:222a '
    'int:222b there4:2234 sim:223c cong:2245 asymp:2248 ne:2260 equiv:2261 le:2264 ge:2265 '
    'sub:2282 sup:2283 nsub:2284 sube:2286 supe:2287 oplus:2295 otimes:2297 perp:22a5 sdot:22c5 '
    'lceil:2308 rceil:2309 lfloor:230a rfloor:230b lang:27e8 rang:27e9 loz:25ca spades:2660 '
    'clubs:2663 hearts:2665 diams:2666 star:2606 check:2713 cross:2717 comma:2c period:2e '
    'colon:3a semi:3b excl:21 quest:3f num:23 dollar:24 percnt:25 lpar:28 rpar:29 ast:2a plus:2b '
    'sol:2f equals:3d lbrack:5b rbrack:5d lbrace:7b rbrace:7d verbar:7c bsol:5c Hat:5e '
    'lowbar:5f grave:60 vert:7c hyphen:2010 commat:40 NewLine:a Tab:9')

# Windows-1252 readings of the references &#128; to &#159;.
_C1 = ('\u20ac\x81\u201a\u0192\u201e\u2026\u2020\u2021\u02c6\u2030\u0160\u2039\u0152\x8d\u017d'
       '\x8f\x90\u2018\u2019\u201c\u201d\u2022\u2013\u2014\u02dc\u2122\u0161\u203a\u0153\x9d'
       '\u017e\u0178')

_entities = {}


def _load():
    # Legacy names also work without the closing semicolon.
    legacy = {'amp': '&', 'lt': '<', 'gt': '>', 'quot': '"', 'AMP': '&', 'LT': '<', 'GT': '>',
              'QUOT': '"', 'COPY': '\xa9', 'REG': '\xae'}
    for offset, name in enumerate(_LATIN1.split()):
        legacy[name] = chr(0xa0 + offset)
    for name, value in legacy.items():
        _entities[name] = value
        _entities[name + ';'] = value
    for offset, name in enumerate(_GREEK.split()):
        if name != 'sigmaf':
            _entities[name + ';'] = chr(0x391 + offset)
        _entities[name.lower() + ';'] = chr(0x3b1 + offset)
    for pair in _OTHERS.split():
        name, code = pair.split(':')
        _entities[name + ';'] = chr(int(code, 16))


def _replace(match):
    s = match.group(1)
    if s[0] == '#':
        if s[1] in 'xX':
            number = int(s[2:].rstrip(';'), 16)
        else:
            number = int(s[1:].rstrip(';'))
        if number == 0:
            return '\ufffd'
        if number == 0x0d:
            return '\r'
        if 0x80 <= number <= 0x9f:
            return _C1[number - 0x80]
        if 0xd800 <= number <= 0xdfff or number > 0x10ffff:
            return '\ufffd'
        if (0x1 <= number <= 0x8 or number == 0xb or 0xe <= number <= 0x1f or number == 0x7f
                or 0xfdd0 <= number <= 0xfdef or number & 0xfffe == 0xfffe):
            return ''
        return chr(number)
    if s in _entities:
        return _entities[s]
    for length in range(len(s) - 1, 1, -1):
        name = s[:length]
        if name in _entities:
            return _entities[name] + s[length:]
    return '&' + s


def unescape(s):
    if '&' not in s:
        return s
    if not _entities:
        _load()
    return re.sub('&(#[0-9]+;?|#[xX][0-9a-fA-F]+;?|[^\t\n\x0c <&#;]{1,32};?)', _replace, s)
