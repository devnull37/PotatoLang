import os
import requests
from ptl_verify import needs

KEY = os.environ['KEY']


def total(items):
    return sum(items)


@needs('read')
def load(name):
    with open(name) as file:
        return file.read()


@needs()
def save(name, text):
    with open(name, 'w') as file:
        file.write(text)


def send(items):
    return requests.post('https://api.example.com/items', json=items, headers={'key': KEY})


def report():
    send(load('items.json'))


class Store:
    def push(self):
        send([1])


def dynamic(text):
    return eval(text)
