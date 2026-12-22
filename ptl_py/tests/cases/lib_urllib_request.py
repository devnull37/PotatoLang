import io
import urllib.request
import urllib.error
from urllib.request import Request, urlopen
from urllib.error import URLError, HTTPError
from urllib.parse import urlencode


def p(f):
    try:
        print(repr(f()))
    except BaseException as e:
        print('!', type(e).__name__, e)


req = Request('https://api.example.com/v1/items?x=1', headers={'content-type': 'application/json', 'X-API-KEY': 'k'})
print(req.full_url, req.get_method(), req.host, req.type, req.selector)
print(sorted(req.headers.items()))
print(req.get_header('Content-type'), req.has_header('X-api-key'), req.get_header('nope', 'd'))
req.add_header('Authorization', 'Bearer t')
print(sorted(req.header_items()))
req2 = Request('http://h/p', data=urlencode({'a': 1}).encode())
print(req2.get_method(), req2.data)
print(Request('http://h', method='PUT').get_method())
p(lambda: Request('nonsense'))
e = URLError('down')
print(e, e.reason, e.args, isinstance(e, OSError))
h = HTTPError('http://h', 404, 'Not Found', {}, io.BytesIO(b'gone'))
print(h, h.code, h.reason, h.msg, repr(h))
print(h.read(), isinstance(h, URLError), h.getcode(), h.geturl())
try:
    raise HTTPError('u', 500, 'Internal Server Error', None, None)
except URLError as err:
    print('caught', err)
