"""What `potato effects` has to find: flows.out has the answers."""
import configparser
import gzip
import logging
import os
import sqlite3
import subprocess
import sys
from dataclasses import dataclass, field
from pathlib import Path

import numpy as np
import ptl_verify as pv
import requests
from os import *

import base
from base import *

# values of the file
KEY = os.environ['KEY']
ROOT = Path(__file__).parent
LOG = open('app.log', 'a')
OPS = {'load': lambda path: open(path).read(), 'size': len}
session = requests.Session()
later = None


def connect():
    global later
    later = sqlite3.connect('app.db')


def uses_session(url): return session.get(url)
def uses_later(): return later.execute('select 1').fetchall()
def uses_log(text): print(text, file=LOG)
def uses_table(name): return OPS[name]('x')
def uses_key(): return KEY.lower()
def uses_root(): return (ROOT / 'a.txt').read_text()
def uses_root_only(): return ROOT / 'a.txt', ROOT.name


# decorators and default values
def logged(func):
    def wrapper(*args):
        with open('calls.log', 'a') as log:
            log.write(func.__name__)
        return func(*args)
    return wrapper


@logged
def add(a, b): return a + b
def total(items): return add(items[0], items[1])
def reads(path, reader=open): return reader(path).read()


# definitions in other statements
if sys.platform == 'win32':
    def save(text): open('C:/x', 'w').write(text)
else:
    def save(text): open('/tmp/x', 'w').write(text)
try:
    import fast_load
except ImportError:
    def fast_load(path): return open(path).read()
def both(): save(fast_load('a'))


# classes
def stored(): return open('x').read()


@dataclass
class Row:
    text: str = field(default_factory=stored)


class Named(base.Store):
    pass


class Table:
    def __init__(self, path):
        self.con = sqlite3.connect(path)
        self.names = []
    def rows(self): return self.con.execute('select 1').fetchall()
    def size(self): return len(self.names)
    @staticmethod
    def help(): return 'help'


class Remote(Table):
    def rows(self): return requests.get('x').json()


class Client:
    def get(self, url): return requests.get(url)


def makes_row(): return Row()
def makes_named(): return Named()
def makes_star(): return Store()
def static(): return Table.help()
def known(tables: 'dict[str, Table]'): return [t.rows() for t in tables.values()]
def plain(user: dict): return user.get('name'), user.items()
def unknown_get(user): return user.get('name')


# libraries
def star_import(): return unlink('x')
def log_file(): logging.basicConfig(filename='app.log')
def log_plain(): logging.basicConfig(level=10)
def config(path):
    c = configparser.ConfigParser()
    c.read(path)
    return c
def array(a): a.tofile('x.bin'); return np.fromfile('x.bin')
def moves(path): return path.replace('y')
def text(name): return name.replace('a', 'b')
def path_home(path): return Path(path).expanduser()
def packs(data): return gzip.compress(data)
def catches():
    try:
        return subprocess.PIPE
    except subprocess.CalledProcessError:
        return isinstance(1, requests.Response)
def finds(name): return getattr(os, name)
def modes(): return open('a', 'w'), Path('a').open('r')
def note(s: requests.Session) -> requests.Response: return None
def note_uses(s: requests.Session): return s.get('x')


# limits
@pv.needs()
def limit_other_name(): return open('x')
@pv.needs('files')
class Limited:
    def reads(self): return open('x')
    def asks(self): return requests.get('x')
