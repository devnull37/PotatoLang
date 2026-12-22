from urllib.error import ContentTooShortError, HTTPError, URLError
import urllib.error

e = URLError('boom')
print(e, e.reason, isinstance(e, OSError), e.args)
h = HTTPError('http://example.invalid/x', 404, 'Not Found', {'A': 'b'}, None)
print(h, h.code, h.reason, h.url, h.filename, h.headers, h.getcode(), repr(h))
print(isinstance(h, URLError), issubclass(HTTPError, URLError), issubclass(ContentTooShortError, URLError))
c = ContentTooShortError('short', (b'', None))
print(c, c.content)
try:
    raise HTTPError('u', 500, 'Server Error', {}, None)
except urllib.error.URLError as err:
    print('caught', err)
