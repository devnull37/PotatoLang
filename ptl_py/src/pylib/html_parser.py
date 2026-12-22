"""An event-driven, forgiving HTML tokenizer (html.parser)."""
import re
from html import unescape

__all__ = ['HTMLParser']

_SPECIAL = re.compile('[&<]')
_PENDING = re.compile(r'[\s;]')
_ENTITY = re.compile('&([a-zA-Z][-.a-zA-Z0-9]*)[^a-zA-Z0-9]')
_CHARACTER = re.compile('&#(?:[0-9]+|[xX][0-9a-fA-F]+)[^0-9a-fA-F]')
_PARTIAL = re.compile('&[a-zA-Z#]')
_OPEN = re.compile('<[a-zA-Z]')
_COMMENT_END = re.compile(r'--\s*>')
_CDATA_END = re.compile(r']\s*]\s*>')
_END_OPEN = re.compile('</[a-zA-Z]')
_NAME = re.compile(r'([a-zA-Z][^\t\n\r\f />\x00]*)(?:\s|/(?!>))*')
_ATTRIBUTE = re.compile(
    r'''((?<=['"\s/])[^\s/>][^\s/=>]*)(\s*=+\s*('[^']*'|"[^"]*"|(?!['"])[^>\s]*))?(?:\s|/(?!>))*''')
_WHOLE_TAG = re.compile(
    r'''<[a-zA-Z][^\t\n\r\f />\x00]*'''
    r'''(?:[\s/]*(?:(?<=['"\s/])[^\s/>][^\s/=>]*'''
    r'''(?:\s*=+\s*(?:'[^']*'|"[^"]*"|(?!['"])[^>\s]*)\s*)?(?:\s|/(?!>))*)*)?\s*''')
_CLOSE_TAG = re.compile(r'</\s*([a-zA-Z][-.a-zA-Z0-9:_]*)\s*>')


class HTMLParser:
    CDATA_CONTENT_ELEMENTS = ('script', 'style')

    def __init__(self, *, convert_charrefs=True):
        self.convert_charrefs = convert_charrefs
        self.reset()

    def reset(self):
        self.rawdata = ''
        self.lasttag = '???'
        self.cdata_elem = None
        self.lineno = 1
        self.offset = 0
        self._starttag_text = None
        self._raw_end = None

    def feed(self, data):
        self.rawdata = self.rawdata + data
        self.goahead(False)

    def close(self):
        self.goahead(True)

    def getpos(self):
        return self.lineno, self.offset

    def get_starttag_text(self):
        return self._starttag_text

    def set_cdata_mode(self, elem):
        self.cdata_elem = elem.lower()
        self._raw_end = re.compile(r'</\s*%s\s*>' % self.cdata_elem, re.I)

    def clear_cdata_mode(self):
        self.cdata_elem = None

    def updatepos(self, i, j):
        if i >= j:
            return j
        lines = self.rawdata.count('\n', i, j)
        if lines:
            self.lineno += lines
            self.offset = j - self.rawdata.rindex('\n', i, j) - 1
        else:
            self.offset += j - i
        return j

    def _text(self, data):
        if self.convert_charrefs and not self.cdata_elem:
            data = unescape(data)
        self.handle_data(data)

    def goahead(self, final):
        data = self.rawdata
        i = 0
        size = len(data)
        while i < size:
            if self.convert_charrefs and not self.cdata_elem:
                j = data.find('<', i)
                if j < 0:
                    amp = data.rfind('&', max(i, size - 34))
                    if amp >= 0 and not _PENDING.search(data, amp):
                        break  # a character reference may continue in the next chunk
                    j = size
            else:
                found = (self._raw_end if self.cdata_elem else _SPECIAL).search(data, i)
                if found:
                    j = found.start()
                elif self.cdata_elem:
                    break
                else:
                    j = size
            if i < j:
                self._text(data[i:j])
            i = self.updatepos(i, j)
            if i == size:
                break
            if data[i] == '<':
                k = self._markup(i)
                if k < 0:
                    if not final:
                        break
                    self._unfinished(i)
                    k = size
                i = self.updatepos(i, k)
                continue
            numeric = data.startswith('&#', i)
            found = (_CHARACTER if numeric else _ENTITY).match(data, i)
            if found:
                if numeric:
                    self.handle_charref(found.group()[2:-1])
                else:
                    self.handle_entityref(found.group(1))
                k = found.end()
                if data[k - 1] != ';':
                    k -= 1
                i = self.updatepos(i, k)
            elif numeric:
                if ';' in data[i:]:
                    self.handle_data('&#')
                    i = self.updatepos(i, i + 2)
                break
            elif (found := _PARTIAL.match(data, i)):
                if final and found.group() == data[i:]:
                    i = self.updatepos(i, i + 1)
                break
            elif i + 1 < size:
                self.handle_data('&')
                i = self.updatepos(i, i + 1)
            else:
                break
        if final and i < size:
            self._text(data[i:size])
            i = self.updatepos(i, size)
        self.rawdata = data[i:]

    def _markup(self, i):
        """Consume the construct at `<`; return its end, or -1 if incomplete."""
        data = self.rawdata
        if _OPEN.match(data, i):
            return self.parse_starttag(i)
        if data.startswith('</', i):
            return self.parse_endtag(i)
        if data.startswith('<!--', i):
            return self.parse_comment(i)
        if data.startswith('<?', i):
            return self.parse_pi(i)
        if data.startswith('<!', i):
            return self.parse_html_declaration(i)
        if i + 1 < len(data):
            self.handle_data('<')
            return i + 1
        return -1

    def _unfinished(self, i):
        """close() met a construct that never ended."""
        data = self.rawdata
        if _OPEN.match(data, i):
            return
        if data.startswith('</', i):
            if i + 2 == len(data):
                self.handle_data('</')
            elif not _END_OPEN.match(data, i):
                self.handle_comment(data[i + 2:])
        elif data.startswith('<!--', i):
            end = len(data)
            for suffix in ('--!', '--', '-'):
                if data.endswith(suffix, i + 4):
                    end -= len(suffix)
                    break
            self.handle_comment(data[i + 4:end])
        elif data.startswith('<![CDATA[', i):
            self.unknown_decl(data[i + 3:])
        elif data[i:i + 9].lower() == '<!doctype':
            self.handle_decl(data[i + 2:])
        elif data.startswith('<!', i):
            self.handle_comment(data[i + 2:])
        elif data.startswith('<?', i):
            self.handle_pi(data[i + 2:])
        else:
            self._text('<')

    def parse_comment(self, i, report=True):
        found = _COMMENT_END.search(self.rawdata, i + 4)
        if not found:
            return -1
        if report:
            self.handle_comment(self.rawdata[i + 4:found.start()])
        return found.end()

    def parse_pi(self, i):
        end = self.rawdata.find('>', i + 2)
        if end < 0:
            return -1
        self.handle_pi(self.rawdata[i + 2:end])
        return end + 1

    def parse_html_declaration(self, i):
        data = self.rawdata
        if data.startswith('<![CDATA[', i):
            end = _CDATA_END.search(data, i + 9)
            if not end:
                return -1
            self.unknown_decl(data[i + 3:end.start()])
            return end.end()
        if data[i:i + 9].lower() == '<!doctype':
            end = data.find('>', i + 9)
            if end < 0:
                return -1
            self.handle_decl(data[i + 2:end])
            return end + 1
        return self.parse_bogus_comment(i)

    def parse_bogus_comment(self, i, report=1):
        end = self.rawdata.find('>', i + 2)
        if end < 0:
            return -1
        if report:
            self.handle_comment(self.rawdata[i + 2:end])
        return end + 1

    def parse_starttag(self, i):
        self._starttag_text = None
        end = self.check_for_whole_start_tag(i)
        if end < 0:
            return end
        data = self.rawdata
        self._starttag_text = data[i:end]
        found = _NAME.match(data, i + 1)
        self.lasttag = tag = found.group(1).lower()
        k = found.end()
        attributes = []
        while k < end:
            found = _ATTRIBUTE.match(data, k)
            if not found:
                break
            name, assigned, value = found.group(1, 2, 3)
            if not assigned:
                value = None
            elif len(value) > 1 and value[0] == value[-1] and value[0] in '\'"':
                value = value[1:-1]
            attributes.append((name.lower(), unescape(value) if value else value))
            k = found.end()
        rest = data[k:end].strip()
        if rest not in ('>', '/>'):
            self.handle_data(data[i:end])
        elif rest == '/>':
            self.handle_startendtag(tag, attributes)
        else:
            self.handle_starttag(tag, attributes)
            if tag in self.CDATA_CONTENT_ELEMENTS:
                self.set_cdata_mode(tag)
        return end

    def check_for_whole_start_tag(self, i):
        data = self.rawdata
        j = _WHOLE_TAG.match(data, i).end()
        following = data[j:j + 1]
        if following == '>':
            return j + 1
        if following == '/':
            return j + 2 if data.startswith('/>', j) else -1
        if not following or (following.isascii() and (following.isalpha() or following == '=')):
            return -1
        return j if j > i else i + 1

    def parse_endtag(self, i):
        data = self.rawdata
        gt = data.find('>', i + 1)
        if gt < 0:
            return -1
        end = gt + 1
        found = _CLOSE_TAG.match(data, i)
        if not found:
            if self.cdata_elem is not None:
                self.handle_data(data[i:end])
                return end
            named = _NAME.match(data, i + 2)
            if not named:
                return i + 3 if data.startswith('</>', i) else self.parse_bogus_comment(i)
            self.handle_endtag(named.group(1).lower())
            return data.find('>', named.end()) + 1
        tag = found.group(1).lower()
        if self.cdata_elem is not None and tag != self.cdata_elem:
            self.handle_data(data[i:end])
            return end
        self.handle_endtag(tag)
        self.clear_cdata_mode()
        return end

    def handle_startendtag(self, tag, attrs):
        self.handle_starttag(tag, attrs)
        self.handle_endtag(tag)

    def handle_starttag(self, tag, attrs):
        pass

    def handle_endtag(self, tag):
        pass

    def handle_charref(self, name):
        pass

    def handle_entityref(self, name):
        pass

    def handle_data(self, data):
        pass

    def handle_comment(self, data):
        pass

    def handle_decl(self, decl):
        pass

    def handle_pi(self, data):
        pass

    def unknown_decl(self, data):
        pass
