"""A small ElementTree: parse, search, change and write XML."""
import re
import sys

_NAME = '[A-Za-z_:\u0080-\U0010ffff][-A-Za-z0-9._:\u0080-\U0010ffff]*'
_START = re.compile('<(' + _NAME + ')')
_ATTR = re.compile('\\s+(' + _NAME + ')\\s*=\\s*("[^<"]*"|\'[^<\']*\')')
_CLOSE = re.compile('\\s*(/?)>')
_END = re.compile('</(' + _NAME + ')\\s*>')
_ENTITY = re.compile('&(#x[0-9a-fA-F]+|#[0-9]+|' + _NAME + ')?(;?)')
_XML = 'http://www.w3.org/XML/1998/namespace'
_PREDEFINED = {'lt': '<', 'gt': '>', 'amp': '&', 'quot': '"', 'apos': "'"}
_HTML_EMPTY = ('area', 'base', 'basefont', 'br', 'col', 'embed', 'frame', 'hr', 'img', 'input', 'isindex', 'link',
               'meta', 'param', 'source', 'track', 'wbr')
_namespace_map = {_XML: 'xml', 'http://www.w3.org/1999/xhtml': 'html',
                  'http://www.w3.org/1999/02/22-rdf-syntax-ns#': 'rdf', 'http://schemas.xmlsoap.org/wsdl/': 'wsdl',
                  'http://www.w3.org/2001/XMLSchema': 'xs', 'http://www.w3.org/2001/XMLSchema-instance': 'xsi',
                  'http://purl.org/dc/elements/1.1/': 'dc'}


class ParseError(SyntaxError):
    pass


class Element:
    def __init__(self, tag, attrib={}, **extra):
        if not isinstance(attrib, dict):
            raise TypeError(f'attrib must be dict, not {type(attrib).__name__}')
        self.tag = tag
        self.attrib = {**attrib, **extra}
        self.text = None
        self.tail = None
        self._children = []

    def __repr__(self):
        return f'<{type(self).__name__} {self.tag!r} at {id(self):#x}>'

    def makeelement(self, tag, attrib):
        return type(self)(tag, attrib)

    def copy(self):
        return self.__copy__()

    def __copy__(self):
        e = self.makeelement(self.tag, self.attrib)
        e.text, e.tail = self.text, self.tail
        e._children = list(self._children)
        return e

    def __len__(self):
        return len(self._children)

    def __getitem__(self, index):
        return self._children[index]

    def __setitem__(self, index, element):
        self._children[index] = element

    def __delitem__(self, index):
        del self._children[index]

    def __iter__(self):
        return iter(self._children)

    def _check(self, element, what):
        if not isinstance(element, Element):
            raise TypeError(f'{what} must be xml.etree.ElementTree.Element, not {type(element).__name__}')

    def append(self, subelement):
        self._check(subelement, 'append() argument 1')
        self._children.append(subelement)

    def extend(self, elements):
        for e in elements:
            self.append(e)

    def insert(self, index, subelement):
        self._check(subelement, 'insert() argument 2')
        self._children.insert(index, subelement)

    def remove(self, subelement):
        self._children.remove(subelement)

    def find(self, path, namespaces=None):
        for e in _select(self, path, namespaces):
            return e
        return None

    def findtext(self, path, default=None, namespaces=None):
        for e in _select(self, path, namespaces):
            return '' if e.text is None else e.text
        return default

    def findall(self, path, namespaces=None):
        return list(_select(self, path, namespaces))

    def iterfind(self, path, namespaces=None):
        return _select(self, path, namespaces)

    def clear(self):
        self.attrib.clear()
        self._children = []
        self.text = self.tail = None

    def get(self, key, default=None):
        return self.attrib.get(key, default)

    def set(self, key, value):
        self.attrib[key] = value

    def keys(self):
        return list(self.attrib.keys())

    def items(self):
        return list(self.attrib.items())

    def iter(self, tag=None):
        if tag == '*':
            tag = None
        return self._iter(tag)

    def _iter(self, tag):
        stack = [self]
        while stack:
            e = stack.pop()
            if tag is None or e.tag == tag:
                yield e
            stack.extend(e._children[::-1])

    def itertext(self):
        if self.text:
            yield self.text
        for e in self:
            yield from e.itertext()
            if e.tail:
                yield e.tail


def SubElement(parent, tag, attrib={}, **extra):
    element = parent.makeelement(tag, {**attrib, **extra})
    parent.append(element)
    return element


def Comment(text=None):
    element = Element(Comment)
    element.text = text
    return element


def ProcessingInstruction(target, text=None):
    element = Element(ProcessingInstruction)
    element.text = target
    if text:
        element.text = element.text + ' ' + text
    return element


PI = ProcessingInstruction


def iselement(element):
    return hasattr(element, 'tag')


class QName:
    def __init__(self, text_or_uri, tag=None):
        if tag:
            text_or_uri = f'{{{text_or_uri}}}{tag}'
        self.text = text_or_uri

    def __str__(self):
        return self.text

    def __repr__(self):
        return f'<QName {self.text!r}>'

    def __hash__(self):
        return hash(self.text)

    def __eq__(self, other):
        return self.text == (other.text if isinstance(other, QName) else other)


# ----- paths

def _steps(path):
    steps, part, depth, quote = [], '', 0, None
    for c in path:
        if quote:
            part += c
            if c == quote:
                quote = None
            continue
        if c in '{[':
            depth += 1
        elif c in '}]':
            depth -= 1
        elif c in '"\'' and depth:
            quote = c
        if c == '/' and not depth:
            steps.append(part)
            part = ''
        else:
            part += c
    steps.append(part)
    return steps


def _expand(name, namespaces):
    if not namespaces or name[:1] == '{' or name in ('*', '.', '..'):
        return name
    if ':' in name:
        prefix, local = name.split(':', 1)
        if prefix not in namespaces:
            raise SyntaxError(f'prefix {prefix!r} not found in prefix map')
        return f'{{{namespaces[prefix]}}}{local}'
    default = namespaces.get('')
    return f'{{{default}}}{name}' if default else name


def _matches(tag, want):
    if want == '*':
        return isinstance(tag, str)
    if want[:3] == '{*}':
        local = want[3:]
        return isinstance(tag, str) and (tag == local or tag.endswith('}' + local))
    if want[-3:] == '}*}' or want[:1] == '{' and want[-2:] == '}*':
        return isinstance(tag, str) and tag.startswith(want[:-1])
    if want[:2] == '{}':
        want = want[2:]
    return tag == want


def _parse_step(step):
    i = 0
    if step[:1] == '{':
        i = step.find('}') + 1
    j = step.find('[', i)
    if j < 0:
        return step, []
    predicates, rest = [], step[j:]
    for m in re.finditer('\\[((?:[^\\]\'"]|\'[^\']*\'|"[^"]*")*)\\]', rest):
        predicates.append(m.group(1).strip())
    if not predicates:
        raise SyntaxError('invalid path')
    return step[:j], predicates


def _filter(found, predicate, namespaces, root):
    m = re.match('(@?)([^=!]*?)\\s*(?:(!?=)\\s*(\'[^\']*\'|"[^"]*"))?$', predicate)
    if not m:
        raise SyntaxError('invalid predicate')
    attribute, name, op, value = m.group(1), m.group(2), m.group(3), m.group(4)
    value = None if value is None else value[1:-1]
    equal = op != '!='
    if attribute:
        name = _expand(name, {k: v for k, v in (namespaces or {}).items() if k})
        return [e for e in found if e.get(name) is not None and (op is None or (e.get(name) == value) == equal)]
    if op is None and (name.lstrip('-').isdigit() or name.startswith('last()')):
        if name.startswith('last()'):
            offset = name[6:].replace(' ', '')
            if offset and offset[0] != '-':
                raise SyntaxError('unsupported expression')
            index = int(offset or 0) - 1
            if index > -1 and offset:
                raise SyntaxError('offset from last() must be negative')
        else:
            index = int(name) - 1
            if index < 0:
                raise SyntaxError('XPath position >= 1 expected')
        parents = {id(c): p for p in root._iter(None) for c in p}
        out = []
        for e in found:
            parent = parents.get(id(e))
            if parent is not None:
                same = [c for c in parent if c.tag == e.tag]
                if -len(same) <= index < len(same) and same[index] is e:
                    out.append(e)
        return out
    if name == '.':
        return [e for e in found if (''.join(e.itertext()) == value) == equal]
    name = _expand(name, namespaces)
    if op is None:
        return [e for e in found if any(_matches(c.tag, name) for c in e)]
    return [e for e in found if any(_matches(c.tag, name) and (''.join(c.itertext()) == value) == equal for c in e)]


def _select(element, path, namespaces):
    if not isinstance(path, str):
        path = str(path)
    if path[-1:] == '/':
        path += '*'
    if path[:1] == '/':
        raise SyntaxError('cannot use absolute path on element')
    found = [element]
    deep = False
    for step in _steps(path):
        if step == '':
            deep = True
            continue
        name, predicates = _parse_step(step)
        if name == '.':
            result = found
        elif name == '..':
            parents = {id(c): p for p in element._iter(None) for c in p}
            result, seen = [], set()
            for e in found:
                p = parents.get(id(e))
                if p is not None and id(p) not in seen:
                    seen.add(id(p))
                    result.append(p)
        else:
            want = _expand(name, namespaces)
            result = []
            for e in found:
                if deep:
                    result.extend([c for c in e._iter(None) if c is not e and _matches(c.tag, want)])
                else:
                    result.extend([c for c in e if _matches(c.tag, want)])
        for predicate in predicates:
            result = _filter(result, predicate, namespaces, element)
        found = result
        deep = False
    return iter(found)


# ----- parsing

def _error(data, pos, message, code=4):
    line = data.count('\n', 0, pos) + 1
    column = pos - (data.rfind('\n', 0, pos) + 1)
    error = ParseError(f'{message}: line {line}, column {column}')
    error.code = code
    error.position = line, column
    return error


def _decode(data, start, text):
    """Replace the references in `text`, which began at `start`."""
    if '&' not in text:
        return text

    def one(m):
        name = m.group(1)
        if name is None or not m.group(2):
            raise _error(data, start + m.end(0) if name else start + m.start(0) + 1, 'not well-formed (invalid token)')
        if name[0] == '#':
            code = int(name[2:], 16) if name[1] == 'x' else int(name[1:])
            if code > 0x10ffff or code == 0:
                raise _error(data, start + m.start(0), 'reference to invalid character number', 14)
            return chr(code)
        if name not in _PREDEFINED:
            raise _error(data, start + m.start(0), 'undefined entity', 11)
        return _PREDEFINED[name]

    return _ENTITY.sub(one, text)


def _qualify(data, pos, name, scope, attribute):
    prefix, colon, local = name.rpartition(':')
    if not colon:
        uri = '' if attribute else scope.get('', '')
    else:
        uri = scope.get(prefix)
        if not uri:
            raise _error(data, pos, 'unbound prefix', 27)
    return f'{{{uri}}}{local}' if uri else local


def _parse_document(text):
    if isinstance(text, (bytes, bytearray)):
        head = bytes(text[:200])
        m = re.match(b'<\\?xml[^>]*encoding=[\'"]([A-Za-z0-9._-]+)', head)
        encoding = m.group(1) if m else 'utf-8'
        if not isinstance(encoding, str):
            encoding = encoding.decode()
        if head[:2] in (b'\xff\xfe', b'\xfe\xff'):
            encoding = 'utf-16'
        text = bytes(text).decode(encoding)
    data = text
    if data[:1] == '\ufeff':
        data = data[1:]
    if '\r' in data:
        data = data.replace('\r\n', '\n').replace('\r', '\n')
    n = len(data)
    pos = 0
    root = None
    stack = []
    last = None
    pending = []

    def flush():
        if pending:
            value = ''.join(pending)
            pending.clear()
            if last is not None:
                last.tail = value
            elif stack:
                stack[-1][0].text = value

    while pos < n:
        lt = data.find('<', pos)
        if lt < 0:
            lt = n
        if lt > pos:
            chunk = data[pos:lt]
            if stack:
                pending.append(_decode(data, pos, chunk))
            elif chunk.strip():
                at = pos + len(chunk) - len(chunk.lstrip())
                if root is not None:
                    raise _error(data, at, 'junk after document element', 9)
                raise _error(data, at, 'syntax error', 2)
        if lt == n:
            break
        if data.startswith('<!--', lt):
            end = data.find('-->', lt + 4)
            if end < 0:
                raise _error(data, lt, 'unclosed token', 5)
            pos = end + 3
        elif data.startswith('<![CDATA[', lt):
            end = data.find(']]>', lt + 9)
            if end < 0 or not stack:
                raise _error(data, lt, 'unclosed CDATA section' if stack else 'syntax error', 20)
            pending.append(data[lt + 9:end])
            pos = end + 3
        elif data.startswith('<!', lt):
            depth, i = 0, lt + 2
            while i < n and (data[i] != '>' or depth):
                depth += 1 if data[i] == '[' else -1 if data[i] == ']' else 0
                i += 1
            if i >= n:
                raise _error(data, lt, 'unclosed token', 5)
            pos = i + 1
        elif data.startswith('<?', lt):
            end = data.find('?>', lt + 2)
            if end < 0:
                raise _error(data, lt, 'unclosed token', 5)
            if lt and data[lt + 2:lt + 5].lower() == 'xml' and data[lt + 5:lt + 6] in (' ', '?'):
                raise _error(data, lt, 'XML or text declaration not at start of entity', 17)
            pos = end + 2
        elif data.startswith('</', lt):
            m = _END.match(data, lt)
            if not m:
                raise _error(data, lt, 'unclosed token' if data.find('>', lt) < 0 else 'not well-formed (invalid token)')
            if not stack or stack[-1][1] != m.group(1):
                raise _error(data, lt + 2, 'mismatched tag', 7)
            flush()
            last = stack.pop()[0]
            pos = m.end()
        else:
            m = _START.match(data, lt)
            if not m:
                raise _error(data, lt + 1, 'not well-formed (invalid token)')
            if root is not None and not stack:
                raise _error(data, lt, 'junk after document element', 9)
            raw = m.group(1)
            i = m.end()
            attributes = []
            seen = set()
            while True:
                a = _ATTR.match(data, i)
                if not a:
                    break
                if a.group(1) in seen:
                    raise _error(data, a.start(1), 'duplicate attribute', 8)
                seen.add(a.group(1))
                value = a.group(2)[1:-1].replace('\n', ' ').replace('\t', ' ')
                attributes.append((a.group(1), _decode(data, a.start(2) + 1, value)))
                i = a.end()
            c = _CLOSE.match(data, i)
            if not c:
                if data.find('>', i) < 0:
                    raise _error(data, lt, 'unclosed token', 5)
                i = re.compile('\\s*(?:' + _NAME + '\\s*=?\\s*)?').match(data, i).end()
                raise _error(data, i, 'not well-formed (invalid token)')
            scope = stack[-1][2] if stack else {'xml': _XML}
            plain = []
            for name, value in attributes:
                if name == 'xmlns' or name.startswith('xmlns:'):
                    scope = dict(scope)
                    scope[name[6:]] = value
                else:
                    plain.append((name, value))
            element = Element(_qualify(data, lt, raw, scope, False),
                              {_qualify(data, lt, k, scope, True): v for k, v in plain})
            flush()
            if stack:
                stack[-1][0].append(element)
            else:
                root = element
            if c.group(1):
                last = element
            else:
                stack.append((element, raw, scope))
                last = None
            pos = c.end()
    if stack or root is None:
        raise _error(data, n, 'no element found', 3)
    return root


def fromstring(text, parser=None):
    return _parse_document(text)


XML = fromstring


def fromstringlist(sequence, parser=None):
    parts = list(sequence)
    return _parse_document((b'' if parts and isinstance(parts[0], bytes) else '').join(parts))


def XMLID(text, parser=None):
    tree = _parse_document(text)
    return tree, {e.get('id'): e for e in tree.iter() if e.get('id')}


class XMLParser:
    def __init__(self, *, target=None, encoding=None):
        self._parts = []

    def feed(self, data):
        self._parts.append(data)

    def close(self):
        return fromstringlist(self._parts)


def _read_source(source):
    if hasattr(source, 'read'):
        return source.read()
    with open(source, 'rb') as f:
        return f.read()


def iterparse(source, events=None, parser=None):
    events = ('end',) if events is None else tuple(events)
    root = _parse_document(_read_source(source))

    def walk(e):
        if 'start' in events:
            yield 'start', e
        for child in e:
            yield from walk(child)
        if 'end' in events:
            yield 'end', e

    return walk(root)


# ----- writing

def _text_error(text):
    raise TypeError(f'cannot serialize {text!r} (type {type(text).__name__})')


def _escape_cdata(text):
    if not isinstance(text, str):
        _text_error(text)
    if '&' in text:
        text = text.replace('&', '&amp;')
    if '<' in text:
        text = text.replace('<', '&lt;')
    if '>' in text:
        text = text.replace('>', '&gt;')
    return text


def _escape_attrib(text):
    text = _escape_cdata(text)
    for old, new in (('"', '&quot;'), ('\r', '&#13;'), ('\n', '&#10;'), ('\t', '&#09;')):
        if old in text:
            text = text.replace(old, new)
    return text


def register_namespace(prefix, uri):
    if re.match('ns\\d+$', prefix):
        raise ValueError('Prefix format reserved for internal use')
    for k, v in list(_namespace_map.items()):
        if k == uri or v == prefix:
            del _namespace_map[k]
    _namespace_map[uri] = prefix


def _names(element, default_namespace):
    qnames = {}
    namespaces = {}
    if default_namespace:
        namespaces[default_namespace] = ''

    def add(name):
        if name in qnames:
            return
        if not isinstance(name, str):
            _text_error(name)
        if name[:1] != '{':
            if default_namespace:
                raise ValueError('cannot use non-qualified names with default_namespace option')
            qnames[name] = name
            return
        uri, tag = name[1:].rsplit('}', 1)
        prefix = namespaces.get(uri)
        if prefix is None:
            prefix = _namespace_map.get(uri)
            if prefix is None:
                prefix = f'ns{len(namespaces)}'
            if prefix != 'xml':
                namespaces[uri] = prefix
        qnames[name] = f'{prefix}:{tag}' if prefix else tag

    for e in element.iter():
        tag = e.tag
        if isinstance(tag, QName):
            add(tag.text)
        elif isinstance(tag, str):
            add(tag)
        elif tag is not None and tag is not Comment and tag is not PI:
            _text_error(tag)
        for key in e.attrib:
            add(key.text if isinstance(key, QName) else key)
    return qnames, namespaces


def _serialize(write, e, qnames, namespaces, short, html):
    tag, text = e.tag, e.text
    if tag is Comment:
        write(f'<!--{text}-->')
    elif tag is ProcessingInstruction:
        write(f'<?{text}?>')
    else:
        tag = qnames[tag.text if isinstance(tag, QName) else tag] if tag is not None else None
        if tag is None:
            if text:
                write(_escape_cdata(text))
            for child in e:
                _serialize(write, child, qnames, None, short, html)
        else:
            write('<' + tag)
            if namespaces:
                for uri, prefix in sorted(namespaces.items(), key=lambda x: x[1]):
                    write(f' xmlns{":" + prefix if prefix else ""}="{_escape_attrib(uri)}"')
            for key, value in e.attrib.items():
                value = qnames.get(value.text, value.text) if isinstance(value, QName) else _escape_attrib(value)
                write(f' {qnames[key.text if isinstance(key, QName) else key]}="{value}"')
            if html:
                write('>')
                name = tag.lower()
                if text:
                    write(text if name in ('script', 'style') else _escape_cdata(text))
                for child in e:
                    _serialize(write, child, qnames, None, short, html)
                if name not in _HTML_EMPTY:
                    write(f'</{tag}>')
            elif text or len(e) or not short:
                write('>')
                if text:
                    write(_escape_cdata(text))
                for child in e:
                    _serialize(write, child, qnames, None, short, html)
                write(f'</{tag}>')
            else:
                write(' />')
    if e.tail:
        write(_escape_cdata(e.tail))


def _render(element, encoding, xml_declaration, default_namespace, method, short):
    """The document as str, or bytes unless `encoding` is 'unicode'."""
    if not method:
        method = 'xml'
    if method not in ('xml', 'html', 'text'):
        raise ValueError(f'unknown method {method!r}')
    if not encoding:
        encoding = 'us-ascii'
    parts = []
    write = parts.append
    lower = encoding.lower()
    if method == 'xml' and (xml_declaration or xml_declaration is None and lower not in ('unicode', 'utf-8', 'us-ascii')):
        declared = 'UTF-8' if lower == 'unicode' else encoding
        write(f"<?xml version='1.0' encoding='{declared}'?>\n")
    if method == 'text':
        for t in element.itertext():
            write(t)
        if element.tail:
            write(element.tail)
    else:
        qnames, namespaces = _names(element, default_namespace)
        _serialize(write, element, qnames, namespaces, short, method == 'html')
    out = ''.join(parts)
    if lower == 'unicode':
        return out
    return out.encode(encoding, 'xmlcharrefreplace')


def tostring(element, encoding=None, method=None, *, xml_declaration=None, default_namespace=None,
             short_empty_elements=True):
    return _render(element, encoding, xml_declaration, default_namespace, method, short_empty_elements)


def tostringlist(element, encoding=None, method=None, *, xml_declaration=None, default_namespace=None,
                 short_empty_elements=True):
    return [tostring(element, encoding, method, xml_declaration=xml_declaration,
                     default_namespace=default_namespace, short_empty_elements=short_empty_elements)]


def dump(elem):
    if not isinstance(elem, ElementTree):
        elem = ElementTree(elem)
    elem.write(sys.stdout, encoding='unicode')
    tail = elem.getroot().tail
    if not tail or tail[-1] != '\n':
        sys.stdout.write('\n')


def indent(tree, space='  ', level=0):
    if isinstance(tree, ElementTree):
        tree = tree.getroot()
    if level < 0:
        raise ValueError(f'Initial indentation level must not be negative, got {level}')
    if not len(tree):
        return

    def children(e, depth):
        inner = '\n' + (depth + 1) * space
        if not e.text or not e.text.strip():
            e.text = inner
        child = None
        for child in e:
            if len(child):
                children(child, depth + 1)
            if not child.tail or not child.tail.strip():
                child.tail = inner
        if not child.tail.strip():
            child.tail = '\n' + depth * space

    children(tree, level)


class ElementTree:
    def __init__(self, element=None, file=None):
        self._root = element
        if file is not None:
            self.parse(file)

    def getroot(self):
        return self._root

    def _setroot(self, element):
        self._root = element

    def parse(self, source, parser=None):
        self._root = _parse_document(_read_source(source))
        return self._root

    def iter(self, tag=None):
        return self._root.iter(tag)

    def _relative(self, path):
        return '.' + path if path[:1] == '/' else path

    def find(self, path, namespaces=None):
        return self._root.find(self._relative(path), namespaces)

    def findtext(self, path, default=None, namespaces=None):
        return self._root.findtext(self._relative(path), default, namespaces)

    def findall(self, path, namespaces=None):
        return self._root.findall(self._relative(path), namespaces)

    def iterfind(self, path, namespaces=None):
        return self._root.iterfind(self._relative(path), namespaces)

    def write(self, file_or_filename, encoding=None, xml_declaration=None, default_namespace=None, method=None, *,
              short_empty_elements=True):
        out = _render(self._root, encoding, xml_declaration, default_namespace, method, short_empty_elements)
        if hasattr(file_or_filename, 'write'):
            file_or_filename.write(out)
        elif isinstance(out, str):
            with open(file_or_filename, 'w', encoding='utf-8') as f:
                f.write(out)
        else:
            with open(file_or_filename, 'wb') as f:
                f.write(out)


def parse(source, parser=None):
    tree = ElementTree()
    tree.parse(source, parser)
    return tree
