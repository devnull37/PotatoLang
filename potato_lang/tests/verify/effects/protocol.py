from typing import Protocol
import requests


class Storage(Protocol):
    def fetch(self, key: str) -> str: ...


class HttpStorage:
    def fetch(self, key: str) -> str:
        return requests.get('http://x/' + key).text


class Service:
    def __init__(self, storage: Storage):
        self.storage = storage

    def show(self, key: str) -> str:
        return self.storage.fetch(key).upper()


def main():
    return Service(HttpStorage()).show('a')
