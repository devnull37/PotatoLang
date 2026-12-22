"""HTTP client over the host's requests, when the sandbox allows the network."""
import _legacy
import base64
import json as _json
from urllib.parse import urlencode

_REASONS = {200: 'OK', 201: 'Created', 202: 'Accepted', 204: 'No Content', 206: 'Partial Content', 301: 'Moved Permanently',
            302: 'Found', 303: 'See Other', 304: 'Not Modified', 307: 'Temporary Redirect', 308: 'Permanent Redirect',
            400: 'Bad Request', 401: 'Unauthorized', 403: 'Forbidden', 404: 'Not Found', 405: 'Method Not Allowed',
            408: 'Request Timeout', 409: 'Conflict', 410: 'Gone', 415: 'Unsupported Media Type', 418: "I'm a Teapot",
            422: 'Unprocessable Entity', 429: 'Too Many Requests', 500: 'Internal Server Error', 501: 'Not Implemented',
            502: 'Bad Gateway', 503: 'Service Unavailable', 504: 'Gateway Timeout'}


class RequestException(IOError):
    def __init__(self, *args, **kwargs):
        self.response = kwargs.pop('response', None)
        self.request = kwargs.pop('request', None)
        super().__init__(*args)


class HTTPError(RequestException):
    pass


class ConnectionError(RequestException):
    pass


class Timeout(RequestException):
    pass


class ConnectTimeout(ConnectionError, Timeout):
    pass


class ReadTimeout(Timeout):
    pass


class TooManyRedirects(RequestException):
    pass


class URLRequired(RequestException):
    pass


class MissingSchema(RequestException, ValueError):
    pass


class InvalidSchema(RequestException, ValueError):
    pass


class InvalidURL(RequestException, ValueError):
    pass


class JSONDecodeError(_json.JSONDecodeError, RequestException):
    pass


class exceptions:
    RequestException = RequestException
    HTTPError = HTTPError
    ConnectionError = ConnectionError
    Timeout = Timeout
    ConnectTimeout = ConnectTimeout
    ReadTimeout = ReadTimeout
    TooManyRedirects = TooManyRedirects
    URLRequired = URLRequired
    MissingSchema = MissingSchema
    InvalidSchema = InvalidSchema
    InvalidURL = InvalidURL
    JSONDecodeError = JSONDecodeError


class codes:
    ok = OK = 200
    created = 201
    accepted = 202
    no_content = 204
    moved_permanently = 301
    found = 302
    not_modified = 304
    bad_request = 400
    unauthorized = 401
    forbidden = 403
    not_found = 404
    method_not_allowed = 405
    conflict = 409
    unprocessable_entity = 422
    too_many_requests = 429
    internal_server_error = 500
    bad_gateway = 502
    service_unavailable = 503
    gateway_timeout = 504


class CaseInsensitiveDict(dict):
    def __init__(self, data=None, **kwargs):
        super().__init__()
        self._names = {}
        self.update(data or {}, **kwargs)

    def __setitem__(self, key, value):
        old = self._names.get(key.lower())
        if old is not None and old != key:
            dict.__delitem__(self, old)
        self._names[key.lower()] = key
        dict.__setitem__(self, key, value)

    def __getitem__(self, key):
        return dict.__getitem__(self, self._names.get(key.lower(), key))

    def __delitem__(self, key):
        dict.__delitem__(self, self._names.pop(key.lower(), key))

    def __contains__(self, key):
        return key.lower() in self._names

    def get(self, key, default=None):
        return self[key] if key in self else default

    def pop(self, key, *default):
        if key in self:
            value = self[key]
            del self[key]
            return value
        return dict.pop(self, key, *default)

    def update(self, data=(), **kwargs):
        for key, value in dict(data, **kwargs).items():
            self[key] = value

    def copy(self):
        return CaseInsensitiveDict(self)


class Request:
    def __init__(self, method=None, url=None, headers=None, body=None):
        self.method = method
        self.url = url
        self.headers = headers
        self.body = body


class Response:
    def __init__(self):
        self.status_code = None
        self.headers = CaseInsensitiveDict()
        self.url = ''
        self.encoding = 'utf-8'
        self.reason = ''
        self.history = []
        self.cookies = {}
        self.request = None
        self._text = ''

    @property
    def text(self):
        return self._text

    @property
    def content(self):
        return self._text.encode('utf-8')

    @property
    def ok(self):
        return self.status_code < 400

    @property
    def is_redirect(self):
        return 'location' in self.headers and self.status_code in (301, 302, 303, 307, 308)

    def __bool__(self):
        return self.ok

    def __repr__(self):
        return f'<Response [{self.status_code}]>'

    def json(self, **kwargs):
        try:
            return _json.loads(self.text, **kwargs)
        except _json.JSONDecodeError as e:
            raise JSONDecodeError(e.msg, e.doc, e.pos)

    def raise_for_status(self):
        code = self.status_code
        if 400 <= code < 600:
            kind = 'Client' if code < 500 else 'Server'
            raise HTTPError(f'{code} {kind} Error: {self.reason} for url: {self.url}', response=self)

    def iter_content(self, chunk_size=1, decode_unicode=False):
        data = self.text if decode_unicode else self.content
        size = chunk_size or max(len(data), 1)
        for i in range(0, len(data), size):
            yield data[i:i + size]

    def iter_lines(self, chunk_size=512, decode_unicode=False, delimiter=None):
        data = self.text if decode_unicode else self.content
        yield from (data.split(delimiter) if delimiter else data.splitlines())

    def close(self):
        pass

    def __enter__(self):
        return self

    def __exit__(self, *exc):
        self.close()


def _pairs(params):
    items = params.items() if hasattr(params, 'items') else params
    return [(k, v) for k, v in items if v is not None]


def request(method, url, params=None, data=None, headers=None, cookies=None, files=None, auth=None, timeout=None,
            allow_redirects=True, proxies=None, hooks=None, stream=None, verify=None, cert=None, json=None):
    method = method.upper()
    url = str(url)
    if '://' not in url:
        raise MissingSchema(f'Invalid URL {url!r}: No scheme supplied. Perhaps you meant https://{url}?')
    if not url.lower().startswith(('http://', 'https://')):
        raise InvalidSchema(f'No connection adapters were found for {url!r}')
    if files is not None:
        raise NotImplementedError('file uploads are not supported in the sandbox')
    sent = CaseInsensitiveDict({k: v for k, v in (headers or {}).items() if v is not None})
    if params:
        query = params if isinstance(params, str) else urlencode(_pairs(params), doseq=True)
        if query:
            url += ('&' if '?' in url else '?') + query
    body = None
    if data:
        if isinstance(data, (str, bytes, bytearray)):
            body = data if isinstance(data, str) else bytes(data).decode('utf-8', 'replace')
        else:
            body = urlencode(_pairs(data), doseq=True)
            if 'content-type' not in sent:
                sent['Content-Type'] = 'application/x-www-form-urlencoded'
    elif json is not None:
        body = _json.dumps(json, allow_nan=False)
        if 'content-type' not in sent:
            sent['Content-Type'] = 'application/json'
    if auth is not None:
        user, password = auth
        sent['Authorization'] = 'Basic ' + base64.b64encode(f'{user}:{password}'.encode('latin-1')).decode()
    if cookies:
        sent['Cookie'] = '; '.join(f'{k}={v}' for k, v in cookies.items())
    if method not in ('GET', 'HEAD', 'DELETE', 'POST', 'PUT', 'PATCH'):
        _legacy.require('network', f'requests.{method.lower()} {url}')
        raise NotImplementedError(f'the sandbox host does not send {method} requests')
    options = {}
    if sent:
        options['headers'] = {k: str(v) for k, v in sent.items()}
    if body is not None and method not in ('GET', 'HEAD', 'DELETE'):
        options['data'] = body
    if timeout is not None:
        options['timeout'] = timeout[-1] if isinstance(timeout, tuple) else timeout
    try:
        raw = _legacy.call('requests.' + method.lower(), url, **options)
    except PermissionError:
        raise
    except OSError as e:
        if 'timed out' in str(e):
            raise ReadTimeout(str(e))
        raise ConnectionError(str(e))
    response = Response()
    response.status_code = raw['status_code']
    response.reason = _REASONS.get(response.status_code, '')
    response.headers = CaseInsensitiveDict(raw['headers'])
    response.url = raw['url']
    response._text = raw['text']
    response.request = Request(method, url, sent, body)
    return response


def get(url, params=None, **kwargs):
    return request('get', url, params=params, **kwargs)


def post(url, data=None, json=None, **kwargs):
    return request('post', url, data=data, json=json, **kwargs)


def put(url, data=None, **kwargs):
    return request('put', url, data=data, **kwargs)


def patch(url, data=None, **kwargs):
    return request('patch', url, data=data, **kwargs)


def delete(url, **kwargs):
    return request('delete', url, **kwargs)


def head(url, **kwargs):
    return request('head', url, **kwargs)


def options(url, **kwargs):
    return request('options', url, **kwargs)


class Session:
    def __init__(self):
        self.headers = CaseInsensitiveDict({'User-Agent': 'python-requests/2.32.3', 'Accept': '*/*'})
        self.params = {}
        self.cookies = {}
        self.auth = None
        self.proxies = {}
        self.verify = True

    def request(self, method, url, params=None, data=None, headers=None, cookies=None, files=None, auth=None,
                timeout=None, allow_redirects=True, proxies=None, hooks=None, stream=None, verify=None, cert=None,
                json=None):
        merged = self.headers.copy()
        merged.update(headers or {})
        query = params if isinstance(params, str) else dict(self.params, **dict(params or {}))
        jar = dict(self.cookies, **dict(cookies or {}))
        return request(method, url, params=query, data=data, headers=merged, cookies=jar, files=files,
                       auth=auth or self.auth, timeout=timeout, json=json)

    def get(self, url, **kwargs):
        return self.request('GET', url, **kwargs)

    def post(self, url, data=None, json=None, **kwargs):
        return self.request('POST', url, data=data, json=json, **kwargs)

    def put(self, url, data=None, **kwargs):
        return self.request('PUT', url, data=data, **kwargs)

    def patch(self, url, data=None, **kwargs):
        return self.request('PATCH', url, data=data, **kwargs)

    def delete(self, url, **kwargs):
        return self.request('DELETE', url, **kwargs)

    def head(self, url, **kwargs):
        return self.request('HEAD', url, **kwargs)

    def mount(self, prefix, adapter):
        pass

    def close(self):
        pass

    def __enter__(self):
        return self

    def __exit__(self, *exc):
        self.close()


def session():
    return Session()
