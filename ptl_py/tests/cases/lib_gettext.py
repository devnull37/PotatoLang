import gettext
import pkgutil
import select
import selectors

_ = gettext.gettext
print(_('hello'), gettext.ngettext('file', 'files', 1), gettext.ngettext('file', 'files', 2), gettext.pgettext('ctx', 'm'), gettext.npgettext('c', 'a', 'b', 0))
print(gettext.dgettext('d', 'x'), gettext.dngettext('d', 'x', 'y', 3), gettext.textdomain(), gettext.textdomain('app'), gettext.textdomain())
print(gettext.bindtextdomain('app', 'locale'), gettext.bindtextdomain('app'))
t = gettext.translation('nothing', fallback=True)
print(type(t).__name__, t.gettext('a'), t.ngettext('a', 'b', 5), t.info(), t.charset())
try:
    gettext.translation('nothing')
except FileNotFoundError as e:
    print(e)
print(gettext.find('nothing'), gettext.find('nothing', all=True))


class Upper(gettext.NullTranslations):
    def gettext(self, m):
        return m.upper()


n = gettext.NullTranslations()
n.add_fallback(Upper())
print(n.gettext('low'), n.pgettext('c', 'q'))
n.install(['ngettext'])
print(_('via _'), ngettext('one', 'many', 2), (lambda: ngettext('one', 'many', 1))())
gettext.install('nothing')
print(_('installed'))

print(select.select([], [], [], 0), select.error is OSError)
with selectors.DefaultSelector() as sel:
    print(type(sel).__name__, len(sel.get_map()), sel.select(0), selectors.EVENT_READ, selectors.EVENT_WRITE)
    try:
        sel.unregister(1)
    except KeyError as e:
        print('KeyError')
    print(selectors.SelectorKey(1, 2, 3, None))
print(pkgutil.ModuleInfo(None, 'x', False))
print(pkgutil.resolve_name('gettext:NullTranslations').__name__, pkgutil.resolve_name('selectors.SelectorKey').__name__)
