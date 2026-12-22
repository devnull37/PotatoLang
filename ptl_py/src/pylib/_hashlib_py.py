"""The parts of hashlib written in Python."""
import hashlib


def file_digest(fileobj, digest, /, *, _bufsize=2 ** 18):
    """Hash the rest of a binary file and return the hash object."""
    h = hashlib.new(digest) if isinstance(digest, str) else digest()
    if hasattr(fileobj, 'getbuffer'):
        h.update(fileobj.getbuffer())
        return h
    if not (hasattr(fileobj, 'readinto') or hasattr(fileobj, 'read')):
        raise ValueError(f"'{fileobj!r}' is not a file-like object in binary reading mode.")
    while True:
        chunk = fileobj.read(_bufsize)
        if not chunk:
            return h
        h.update(chunk)
