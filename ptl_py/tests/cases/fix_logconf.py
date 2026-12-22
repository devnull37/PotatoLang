# logging.config, logging.handlers, asyncio.Barrier, errno and os.strerror
import asyncio
import errno
import io
import logging
import logging.config
import logging.handlers
import os
import queue
import sys

logging.config.dictConfig({
    'version': 1,
    'formatters': {'short': {'format': '{levelname} {name}: {message}', 'style': '{'}},
    'filters': {'only': {'name': 'svc'}},
    'handlers': {
        'out': {'class': 'logging.StreamHandler', 'stream': 'ext://sys.stdout', 'formatter': 'short', 'level': 'INFO'},
        'mem': {'class': 'logging.handlers.MemoryHandler', 'capacity': 3, 'target': 'out'},
    },
    'loggers': {'svc': {'level': 'DEBUG', 'handlers': ['mem'], 'propagate': False}},
    'root': {'level': 'WARNING', 'handlers': ['out']},
})
log = logging.getLogger('svc')
log.debug('one')
log.info('two')
print('buffered')
log.info('three')
log.error('four')
logging.getLogger('other').warning('root %s', 'gets it')

rot = logging.handlers.RotatingFileHandler('rot.log', maxBytes=30, backupCount=2)
files = logging.getLogger('files')
files.addHandler(rot)
files.propagate = False
for i in range(8):
    files.error('message number %d', i)
rot.close()
for name in ('rot.log', 'rot.log.1', 'rot.log.2', 'rot.log.3'):
    if os.path.exists(name):
        with open(name) as f:
            print(name, f.read().split())
        os.remove(name)

q = queue.Queue()
listener = logging.handlers.QueueListener(q, logging.StreamHandler(sys.stdout))
queued = logging.getLogger('queued')
queued.addHandler(logging.handlers.QueueHandler(q))
queued.propagate = False
listener.start()
queued.error('queued %d', 1)
listener.stop()

print(errno.ENOENT, errno.errorcode[13], os.strerror(2), os.strerror(17), errno.errorcode[errno.ENOTEMPTY])


async def main():
    barrier = asyncio.Barrier(3)

    async def party(i):
        await asyncio.sleep(0.001 * i)
        pos = await barrier.wait()
        return f'{i}:{pos}'
    print(await asyncio.gather(*map(party, range(3))), barrier.n_waiting, barrier.broken, barrier.parties)
    t = asyncio.create_task(barrier.wait())
    await asyncio.sleep(0)
    await barrier.abort()
    try:
        await t
    except asyncio.BrokenBarrierError:
        print('broken', barrier.broken)

asyncio.run(main())
