import asyncio
import contextvars
import re
import threading
from concurrent.futures import ThreadPoolExecutor
from contextvars import Context, ContextVar, Token, copy_context


def show(label, fn):
    try:
        print(label, fn())
    except Exception as e:
        print(label, type(e).__name__, re.sub(r' at 0x[0-9a-f]+', '', str(e)))


def bare(v):
    return re.sub(r' at 0x[0-9a-f]+', '', repr(v))


user = ContextVar('user', default='anon')
req = ContextVar('req')
print(user.name, user.get(), req.get('none'), bare(user), bare(req))
show('unset', req.get)
t1 = req.set(1)
t2 = req.set(2)
print(req.get(), t2.old_value, t1.old_value, bare(t1.old_value), t1.var is req)
req.reset(t2)
print(req.get(), bare(t2))
show('twice', lambda: req.reset(t2))
show('other var', lambda: user.reset(t1))
show('not token', lambda: req.reset(5))
show('name', lambda: ContextVar(3))
req.reset(t1)
show('after reset', req.get)

ctx = copy_context()
print(len(ctx), user in ctx, ctx.get(user), ctx.get(user, 'd'), isinstance(Token.MISSING, type(t1.old_value)))


def change():
    user.set('bob')
    return user.get()


print(ctx.run(change), user.get(), ctx[user], user in ctx, list(ctx) == [user], len(ctx.items()))
empty = Context()
print(empty.run(user.get), len(empty))


def reenter():
    ctx.run(print)


show('reenter', lambda: ctx.run(reenter))


def foreign():
    tok = user.set('x')
    return tok


show('foreign', lambda: user.reset(ctx.run(foreign)))
print(ctx.run(lambda a, b=1: a + b, 2, b=3), ContextVar[int].__name__ if hasattr(ContextVar[int], '__name__') else '?')


async def worker(name, delay):
    before = user.get()
    user.set(name)
    await asyncio.sleep(delay)
    return before, user.get()


async def main():
    user.set('main')
    results = await asyncio.gather(worker('a', 0.02), worker('b', 0.01))
    print(results, user.get())
    async with asyncio.TaskGroup() as tg:
        t = tg.create_task(worker('g', 0))
    print(t.result(), user.get())
    seen = []
    loop = asyncio.get_running_loop()
    user.set('cb')
    loop.call_soon(lambda: seen.append(user.get()))
    fut = loop.create_future()
    fut.add_done_callback(lambda f: seen.append(user.get()))
    user.set('later')
    fut.set_result(None)
    await asyncio.sleep(0.01)
    print(seen, await asyncio.to_thread(user.get))
    custom = contextvars.Context()
    custom.run(user.set, 'custom')
    print(await asyncio.create_task(worker('c', 0), context=custom), custom[user])


asyncio.run(main())
print(user.get())
user.set('top')
out = []
t = threading.Thread(target=lambda: out.append(user.get()))
t.start()
t.join()
with ThreadPoolExecutor(1) as pool:
    out.append(pool.submit(user.get).result())
print(out, user.get())
