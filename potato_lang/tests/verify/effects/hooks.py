import json
import threading
import httpx


class Downloader(threading.Thread):
    def __init__(self, url):
        super().__init__()
        self.url = url

    def run(self):
        self.text = httpx.get(self.url).text


def download(url):
    t = Downloader(url)
    t.start()
    t.join()


class Encoder(json.JSONEncoder):
    def default(self, o):
        return open(o).read()


def encode(x):
    return json.dumps(x, cls=Encoder)


class Pages:
    def __aiter__(self):
        return self

    async def __anext__(self):
        async with httpx.AsyncClient() as client:
            return (await client.get('http://x')).json()


async def count():
    return len([p async for p in Pages()])


class FileCache(dict):
    def __missing__(self, key):
        return open(key).read()


def cached(cache: FileCache, name: str):
    return cache[name]
