import tarfile
import time
import timeit
import urllib.request
import zipfile
import matplotlib.pyplot as plt
import pandas as pd
from PIL import Image


def unpack(archive, dest):
    with tarfile.open(archive) as tar:
        tar.extractall(dest)


def unzip(archive, dest):
    with zipfile.ZipFile(archive) as z:
        z.extractall(dest)


def download(url, out):
    urllib.request.urlretrieve(url, out)


def plot(xs, out):
    plt.plot(xs)
    plt.savefig(out)


def thumb(src, out):
    img = Image.open(src)
    img.save(out)


def blank(out):
    Image.new('RGB', (64, 64)).save(out)


def frame(rows, out):
    pd.DataFrame(rows).to_json(out)


def run_name():
    return 'run-' + time.strftime('%Y%m%d-%H%M%S')


def timed():
    return timeit.default_timer()
