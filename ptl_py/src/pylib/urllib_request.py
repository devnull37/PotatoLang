"""urlopen over the host's requests, when the sandbox allows the network."""
import _legacy
import io
from urllib.error import URLError, HTTPError, ContentTooShortError
from urllib.parse import urlencode, quote, unquote

_REASONS = {200: 'OK', 201: 'Created', 204: 'No Content', 301: 'Moved Permanently', 302: 'Found', 304: 'Not Modified',
            400: 'Bad Request', 401: 'Unauthorized', 403: 'Forbidden', 404: 'Not Found', 405: 'Method Not Allowed',
            409: 'Conflict', 422: 'Unprocessable Entity', 429: 'Too Many Requests', 500: 'Internal Server Error',
            502: 'Bad Gateway', 503: 'Service Unavailable', 504: 'Gateway Timeout'}


class Request:
    def __init__(self, url, data=None, headers={}, origin_req_host=None, unverifiable=False, method=None):
        if '://' not in url and not url.startswith('data:'):
            raise ValueError(f'unknown url type: {url!r}')
        self.full_url = url
        self.data = data
        self.headers = {}
        self.unredirected_hdrs = {}
        self.method = method
        for key, value in headers.items():
            self.add_header(key, value)

    @property
    def type(self):
        return self.full_url.split(':', 1)[0]

    @property
    def host(self):
        return self.full_url.split('://', 1)[-1].split('/', 1)[0]

    @property
    def selector(self):
        rest = self.full_url.split('://', 1)[-1]
        i = rest.find('/')
        return rest[i:] if i >= 0 else '/'

    def get_method(self):
        if self.method is not None:
            return self.method
        return 'POST' if self.data is not None else 'GET'

    def get_full_url(self):
        return self.full_url

    def add_header(self, key, val):
        self.headers[key.capitalize()] = val

    def add_unredirected_header(self, key, val):
        self.unredirected_hdrs[key.capitalize()] = val

    def has_header(self, header_name):
        return header_name in self.headers or header_name in self.unredirected_hdrs

    def get_header(self, header_name, default=None):
        return self.headers.get(header_name, self.unredirected_hdrs.get(header_name, default))

    def remove_header(self, header_name):
        self.headers.pop(header_name, None)

    def header_items(self):
        return list(dict(self.unredirected_hdrs, **self.headers).items())


class _Headers(dict):
    def __getitem__(self, key):
        return dict.get(self, key.lower())

    def get(self, key, default=None):
        return dict.get(self, key.lower(), default)

    def __contains__(self, key):
        return dict.__contains__(self, key.lower())

    def get_content_type(self):
        return self.get('content-type', 'text/plain').split(';')[0].strip().lower()

    def get_content_charset(self, failobj=None):
        for part in self.get('content-type', '').split(';')[1:]:
            name, _, value = part.partition('=')
            if name.strip().lower() == 'charset':
                return value.strip().strip('"').lower()
        return failobj


class HTTPResponse:
    def __init__(self, data, url, status, headers):
        self._body = io.BytesIO(data)
        self.url = url
        self.status = self.code = status
        self.reason = self.msg = _REASONS.get(status, '')
        self.headers = headers

    def read(self, amt=None):
        return self._body.read() if amt is None else self._body.read(amt)

    def readline(self):
        return self._body.readline()

    def readlines(self):
        return self._body.readlines()

    def __iter__(self):
        while True:
            line = self._body.readline()
            if not line:
                return
            yield line

    def getcode(self):
        return self.status

    def geturl(self):
        return self.url

    def info(self):
        return self.headers

    def getheader(self, name, default=None):
        return self.headers.get(name, default)

    def getheaders(self):
        return list(self.headers.items())

    def close(self):
        pass

    def __enter__(self):
        return self

    def __exit__(self, *exc):
        self.close()


def urlopen(url, data=None, timeout=None, *, context=None):
    if isinstance(url, str):
        req = Request(url, data)
    else:
        req = url
        if data is not None:
            req.data = data
    target = req.full_url
    if req.type not in ('http', 'https'):
        _legacy.require('filesystem', f'urlopen {target}')
        raise URLError(f'unknown url type: {req.type}')
    method = req.get_method().upper()
    headers = {k: str(v) for k, v in req.header_items()}
    options = {}
    if req.data is not None and method in ('POST', 'PUT', 'PATCH'):
        body = req.data
        options['data'] = body if isinstance(body, str) else bytes(body).decode('utf-8', 'replace')
        headers.setdefault('Content-type', 'application/x-www-form-urlencoded')
    if headers:
        options['headers'] = headers
    if isinstance(timeout, (int, float)):
        options['timeout'] = timeout
    if method not in ('GET', 'HEAD', 'DELETE', 'POST', 'PUT', 'PATCH'):
        _legacy.require('network', f'urlopen {target}')
        raise URLError(f'the sandbox host does not send {method} requests')
    try:
        raw = _legacy.call('requests.' + method.lower(), target, **options)
    except PermissionError:
        raise
    except OSError as e:
        raise URLError(str(e))
    status = raw['status_code']
    body = raw['text'].encode('utf-8')
    received = _Headers({k.lower(): v for k, v in raw['headers'].items()})
    if status >= 300:
        raise HTTPError(raw['url'], status, _REASONS.get(status, ''), received, io.BytesIO(body))
    return HTTPResponse(body, raw['url'], status, received)


def urlretrieve(url, filename=None, reporthook=None, data=None):
    with urlopen(url, data) as response:
        content = response.read()
        headers = response.headers
    if filename is None:
        import tempfile
        fd, filename = tempfile.mkstemp()
        import os
        os.close(fd)
    with open(filename, 'wb') as f:
        f.write(content)
    return filename, headers
