import random
from html.parser import HTMLParser


class Log(HTMLParser):
    def __init__(self, **kw):
        super().__init__(**kw)
        self.events = []

    def note(self, *e):
        self.events.append(e)

    def handle_starttag(self, tag, attrs):
        self.note('start', tag, attrs)

    def handle_endtag(self, tag):
        self.note('end', tag)

    def handle_startendtag(self, tag, attrs):
        self.note('startend', tag, attrs)

    def handle_data(self, data):
        self.note('data', data)

    def handle_comment(self, data):
        self.note('comment', data)

    def handle_decl(self, data):
        self.note('decl', data)

    def handle_pi(self, data):
        self.note('pi', data)

    def unknown_decl(self, data):
        self.note('unknown', data)

    def handle_charref(self, name):
        self.note('charref', name)

    def handle_entityref(self, name):
        self.note('entityref', name)


def run(text, chunk=None, **kw):
    p = Log(**kw)
    if chunk:
        for i in range(0, len(text), chunk):
            p.feed(text[i:i + chunk])
    else:
        p.feed(text)
    p.close()
    return p.events, p.getpos(), p.rawdata


page = '''<!DOCTYPE html>
<html lang="en"><head><meta charset=utf-8><title>T &amp; U</title>
<style>a > b { color: red }</style><script>if (a < b && c > "</div>") {}</script></head>
<body class='main page' data-x = "1 &lt; 2" hidden>
<!-- a comment --> <![CDATA[raw <stuff>]]> <?php echo 1 ?>
<p>Hello<br/>World &copy; &#169; &#xA9; &unknown; &amp &ampx</p >
<a href="/x?a=1&b=2&amp;c=3" HREF=y>Link</A><img src=pic.png alt=""/>
<input type=checkbox checked disabled=><div/ ><ul><li>one<li>two</ul></body></html>'''
for e in run(page)[0]:
    print(e)
print(run(page)[1:])
for e in run(page, convert_charrefs=False)[0]:
    print(e)
for chunk in (1, 7, 64):
    print(chunk, run(page, chunk)[0] == run(page)[0], len(run(page, chunk)[0]),
          len(run(page, chunk, convert_charrefs=False)[0]))

pieces = ['<![CDATA[', ']]>', '<![', '<?', '-', '--!',  '<', '>', '/', '!', '-', '?', '&', '#', ';', '=', '"', "'", ' ', '\n', 'a', 'div', 'x', '1', '<a ', '</a>',
          '<!--', '-->', '<!', '</', 'script', '<script>', '</script>', '<br/>', '&amp;', '&#65;', 'href=', '<!DOCTYPE ']
rng = random.Random(5)
total = 0
for i in range(700):
    text = ''.join(rng.choice(pieces) for _ in range(rng.randrange(1, 9)))
    out = []
    for convert in (True, False):
        for chunk in (None, 3):
            out.append(run(text, chunk, convert_charrefs=convert))
    total += len(out)
    print(repr(text), out)


class Links(HTMLParser):
    def __init__(self):
        super().__init__()
        self.links = []
        self.text = []

    def handle_starttag(self, tag, attrs):
        if tag == 'a':
            self.links.append(dict(attrs).get('href'))

    def handle_data(self, data):
        if data.strip():
            self.text.append(data.strip())


p = Links()
p.feed(page)
print(p.links, p.text)
print(p.get_starttag_text(), p.lasttag)
p.reset()
p.feed('<a href=z>')
print(p.links, p.getpos(), total)
