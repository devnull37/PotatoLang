# Unicode predicates and case mappings.
words = ["①", "²", "½", "一", "Ⅻ", "ǈ", "Aǈ", "ǈa", "℘", "a½", "a\u0301", "ﬁ", "ß", "ẞ", "ᾳ", "ǅ", "İ", "ı", "µ", "ς", "Σίσυφος", "中a b", "café au lait", "ABC", "Hello World", "x1", "_a", "1a", "ა", "ⓐ", "٣"]
for w in words:
    print(ascii(w), w.isdigit(), w.isdecimal(), w.isnumeric(), w.isalpha(), w.isalnum(), w.isupper(), w.islower(), w.istitle(), w.isidentifier())
for w in words:
    print(ascii(w), ascii(w.casefold()), ascii(w.title()), ascii(w.capitalize()), ascii(w.swapcase()), ascii(w.upper()), ascii(w.lower()))
