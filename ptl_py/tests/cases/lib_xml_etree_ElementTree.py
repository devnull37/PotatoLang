import io
import os
import xml.etree.ElementTree as ET
from xml.etree import ElementTree
from xml.etree.ElementTree import Element, SubElement, tostring


def p(f):
    try:
        print(repr(f()))
    except BaseException as e:
        print('!', type(e).__name__, e)


DOC = '''<?xml version="1.0" encoding="UTF-8"?>
<!-- a catalogue -->
<catalog region="eu">
  <book id="b1" lang="en">
    <title>Learning XML</title>
    <author>Ann &amp; Bo</author>
    <price cur="USD">39.95</price>
  </book>
  <book id="b2">
    <title><![CDATA[<Raw> & more]]></title>
    <price cur="EUR">12.50</price>
    <tags><tag>a</tag><tag>b</tag><tag>c</tag></tags>
  </book>
  <magazine id="m1"><title>Weekly &#x263A; &#65;</title></magazine>
  <empty/>
</catalog>'''

root = ET.fromstring(DOC)
print(root.tag, root.attrib, len(root), ElementTree is ET)
for child in root:
    print(child.tag, child.get('id'), child.get('nope', '-'), len(child), repr(child.text), repr(child.tail))
for b in root.findall('book'):
    print(b.find('title').text, b.findtext('author'), b.findtext('author', 'anon'), float(b.find('price').text))
for path in ['book/title', './book/price', './/title', './/tag', '*/title', './/book//tag', 'book/tags/tag', 'nothing',
             './/*[@cur]', "book[@id='b2']/title", "book[@lang]", ".//price[@cur='EUR']", 'book[tags]', "book[title='Learning XML']",
             'book[1]/title', 'book[2]/price', 'book[last()]/title', './/tag[2]', './/tag[last()-1]', ".//title[.='Learning XML']",
             './/price/..', '.', 'book/', "book[@id!='b1']"]:
    p(lambda: [(e.tag, (e.text or '').strip()) for e in root.findall(path)])
p(lambda: root.find('.//tag').text)
p(lambda: root.find('zzz'))
p(lambda: root.findtext('empty'))
p(lambda: root.findtext('zzz', 'd'))
p(lambda: root.findall('/book'))
print([e.tag for e in root.iter()])
print([e.text for e in root.iter('title')])
print(''.join(root.find('book').itertext()).split())
print(sorted(root.find('book').keys()), sorted(root.find('book').items()), root[0][0].tag, [e.tag for e in root[1:3]])

r = Element('root', {'v': '1'}, extra='2')
a = SubElement(r, 'a', attrib={'q': 'x"<>&\n\t'})
a.text = 'some <text> & "quotes" é'
a.tail = 'tail'
b = SubElement(r, 'b')
r.append(ET.Comment(' note '))
r.append(ET.ProcessingInstruction('pi', 'data'))
r.insert(0, Element('first'))
print(tostring(r))
print(tostring(r, encoding='unicode'))
print(tostring(r, encoding='utf-8'))
print(tostring(r, encoding='utf-8', xml_declaration=True))
print(tostring(r, encoding='unicode', method='text'))
print(tostring(b, encoding='unicode', short_empty_elements=False))
r.remove(b)
del r[0]
r.set('v', '3')
print(tostring(r, encoding='unicode'), len(r))
p(lambda: r.remove(b))
p(lambda: r.append('x'))
bad = Element('n')
bad.set('k', 5)
p(lambda: tostring(bad))
html = ET.fromstring('<html><head><meta a="1"/></head><body><br/><p>x</p></body></html>')
print(tostring(html, encoding='unicode', method='html'))

tree = ET.ElementTree(root)
ET.indent(tree, space='    ')
tree.write('lib_et_tmp.xml', encoding='unicode')
with open('lib_et_tmp.xml') as f:
    print(f.read())
tree.write('lib_et_tmp.xml', encoding='utf-8', xml_declaration=True)
again = ET.parse('lib_et_tmp.xml')
print(again.getroot().tag, again.find('.//author').text, again.findall('book')[1].get('id'), len(again.findall('.//tag')))
os.remove('lib_et_tmp.xml')

doc = Element('people')
for name, age in [('Ann', 30), ('Bob', 25)]:
    person = SubElement(doc, 'person', id=str(age))
    SubElement(person, 'name').text = name
    SubElement(person, 'age').text = str(age)
ET.indent(doc)
ET.dump(doc)
buf = io.BytesIO()
ET.ElementTree(doc).write(buf)
print(buf.getvalue()[:60])
p(lambda: ET.parse(io.StringIO('<a><b/></a>')).getroot()[0].tag)
print([(event, e.tag) for event, e in ET.iterparse(io.StringIO('<a><b><c/></b></a>'), events=('start', 'end'))])

ns = ET.fromstring('<r xmlns="urn:d" xmlns:x="urn:x"><item x:id="1"><x:name>n</x:name></item></r>')
print(ns.tag, [c.tag for c in ns], ns[0].attrib, ns[0][0].tag)
print(ns.find('{urn:d}item/{urn:x}name').text, ns.find('d:item/x:name', {'d': 'urn:d', 'x': 'urn:x'}).text,
      ns.find('item', {'': 'urn:d'}) is not None, len(ns.findall('{*}item')), ns.find('item'))
print(tostring(ns, encoding='unicode'))
ET.register_namespace('x', 'urn:x')
print(tostring(ns, encoding='unicode'))
print(ET.iselement(ns), str(ET.QName('urn:q', 't')))

for text in ['', 'abc', '<a>', '<a></b>', '<a><b></a></b>', '<a/><b/>', '<a x="1" x="2"/>', '<a>&nope;</a>', '<a>& </a>',
             '<a x=1/>', '<a', '<a>\n  <b>\n</a>', '<p:a/>', '<a>text</a> tail', '<!-- only -->']:
    try:
        ET.fromstring(text)
        print('parsed', repr(text))
    except ET.ParseError as e:
        print(repr(text), '->', e, e.position)
print(issubclass(ET.ParseError, SyntaxError))
