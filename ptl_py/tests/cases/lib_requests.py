import requests
from requests import Session, Response, HTTPError, RequestException


def p(f):
    try:
        print(repr(f()))
    except BaseException as e:
        print('!', type(e).__name__, e)


print(requests.codes.ok, requests.codes.not_found, requests.codes.created)
for name in ['RequestException', 'HTTPError', 'ConnectionError', 'Timeout', 'ConnectTimeout', 'ReadTimeout',
             'TooManyRedirects', 'MissingSchema', 'InvalidURL', 'JSONDecodeError']:
    cls = getattr(requests.exceptions, name)
    print(name, cls.__name__, issubclass(cls, requests.exceptions.RequestException), issubclass(cls, IOError),
          issubclass(cls, ValueError))
p(lambda: requests.get('example.com/x'))
r = Response()
r.status_code = 200
print(r, r.ok, bool(r))
p(lambda: r.raise_for_status())
r.status_code = 404
r.reason = 'Not Found'
r.url = 'http://h/x'
print(r, r.ok, bool(r))
try:
    r.raise_for_status()
except RequestException as e:
    print(type(e).__name__, e, e.response is r, e.response.status_code)
r.status_code = 503
r.reason = 'Service Unavailable'
p(lambda: r.raise_for_status())
s = Session()
s.headers.update({'X-Token': 'abc'})
print(s.headers['x-token'], s.headers.get('X-TOKEN'), 'x-token' in s.headers, 'accept' in s.headers)
with requests.Session() as s2:
    s2.params = {'k': 'v'}
    print(sorted(s2.params))
