import csv
import io

rows = [[1, 'a', 2.5, None], ['x,y', 'q"q', 'line\nbreak', ''], [''], [None], [], [True, False], ['a b', ' lead'], ('t', -1, 1e300),
        [float('nan'), float('-inf'), 10 ** 30], ['\r', '\\', "'"], iter([1, 2]), 'abc', {'k': 1}]
for kw in [{}, {'delimiter': ';'}, {'delimiter': '1'}, {'lineterminator': '\n'}, {'lineterminator': 'xa'}, {'quotechar': "'"},
           {'quoting': csv.QUOTE_ALL}, {'quoting': csv.QUOTE_NONNUMERIC}, {'delimiter': '.', 'escapechar': '\\'}, {'delimiter': 'e'}]:
    f = io.StringIO()
    w = csv.writer(f, **kw)
    for r in rows:
        if not hasattr(r, '__next__'):
            w.writerow(r)
    w.writerow(iter([1, 'z']))
    print(kw, repr(f.getvalue()))
    if kw.get('lineterminator') != 'xa':
        f.seek(0)
        try:
            print(list(csv.reader(f, **kw)))
        except ValueError as e:
            print('ValueError', e)
for text in ['a,b\r\n', 'a,b\n', 'a,b\r', 'a,b', '', '\n', '\r\n', ',', 'a\rb', '"x"y,z', 'é,ü\n', 'a,,b\n']:
    try:
        print(list(csv.reader([text])))
    except csv.Error as e:
        print('Error', e)
try:
    csv.writer(io.StringIO()).writerow(5)
except csv.Error as e:
    print(e)
r = csv.reader(['a|b', 'c|d'], delimiter='|')
print(next(r), r.line_num, next(r), r.line_num)
print(list(csv.DictReader(io.StringIO('a,b\n1,2\n\n3\n4,5,6\n'))))
