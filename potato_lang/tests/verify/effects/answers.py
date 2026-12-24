import subprocess
from pathlib import Path
import anthropic
import requests
from ptl_verify import needs


@needs()
def names(r: requests.Response) -> list[str]:
    return [x['name'] for x in r.json()['items']]


@needs()
def good(r: subprocess.CompletedProcess) -> bool:
    return r.returncode == 0


@needs()
def text_of(m: anthropic.types.Message) -> str:
    return ''.join(b.text for b in m.content if b.type == 'text')


@needs()
def tidy(df):
    return df.rename(columns={'a': 'b'}).replace({'x': None})
