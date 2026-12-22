"""Handlers of `logging.handlers` that work without threads or a network."""
import logging
import os

__all__ = ['BaseRotatingHandler', 'RotatingFileHandler', 'TimedRotatingFileHandler', 'BufferingHandler',
           'MemoryHandler', 'QueueHandler', 'QueueListener', 'WatchedFileHandler']


class BaseRotatingHandler(logging.FileHandler):
    namer = None
    rotator = None

    def emit(self, record):
        try:
            if self.shouldRollover(record):
                self.doRollover()
            logging.FileHandler.emit(self, record)
        except RecursionError:
            raise
        except Exception:
            self.handleError(record)

    def rotation_filename(self, default_name):
        return default_name if self.namer is None else self.namer(default_name)

    def rotate(self, source, dest):
        if self.rotator is not None:
            self.rotator(source, dest)
        elif os.path.exists(source):
            os.replace(source, dest)


class RotatingFileHandler(BaseRotatingHandler):
    def __init__(self, filename, mode='a', maxBytes=0, backupCount=0, encoding=None, delay=False, errors=None):
        if maxBytes > 0:
            mode = 'a'
        super().__init__(filename, mode, encoding, delay, errors)
        self.maxBytes = maxBytes
        self.backupCount = backupCount

    def shouldRollover(self, record):
        if self.stream is None:
            self.stream = self._open()
        if self.maxBytes <= 0:
            return False
        self.stream.seek(0, 2)
        at = self.stream.tell()
        if not at:
            return False
        return at + len('%s\n' % self.format(record)) >= self.maxBytes

    def doRollover(self):
        if self.stream is not None:
            self.stream.close()
            self.stream = None
        if self.backupCount > 0:
            for i in range(self.backupCount - 1, 0, -1):
                source = self.rotation_filename('%s.%d' % (self.baseFilename, i))
                if os.path.exists(source):
                    os.replace(source, self.rotation_filename('%s.%d' % (self.baseFilename, i + 1)))
            self.rotate(self.baseFilename, self.rotation_filename(self.baseFilename + '.1'))
        self.stream = self._open()


class TimedRotatingFileHandler(BaseRotatingHandler):
    _UNITS = {'S': 1, 'M': 60, 'H': 3600, 'D': 86400, 'MIDNIGHT': 86400}

    def __init__(self, filename, when='h', interval=1, backupCount=0, encoding=None, delay=False, utc=False,
                 atTime=None, errors=None):
        super().__init__(filename, 'a', encoding, delay, errors)
        self.when = when.upper()
        unit = self._UNITS.get(self.when)
        if unit is None:
            if not self.when.startswith('W'):
                raise ValueError('Invalid rollover interval specified: %s' % self.when)
            unit = 7 * 86400
        self.interval = unit * interval
        self.backupCount = backupCount
        self.utc = utc
        import time
        self._time = time
        self.rolloverAt = time.time() + self.interval

    def shouldRollover(self, record):
        return self._time.time() >= self.rolloverAt

    def doRollover(self):
        if self.stream is not None:
            self.stream.close()
            self.stream = None
        stamp = self._time.strftime('%Y-%m-%d_%H-%M-%S', self._time.localtime(self.rolloverAt - self.interval))
        self.rotate(self.baseFilename, self.rotation_filename(self.baseFilename + '.' + stamp))
        self.rolloverAt += self.interval
        self.stream = self._open()


class WatchedFileHandler(logging.FileHandler):
    pass


class BufferingHandler(logging.Handler):
    def __init__(self, capacity):
        logging.Handler.__init__(self)
        self.capacity = capacity
        self.buffer = []

    def shouldFlush(self, record):
        return len(self.buffer) >= self.capacity

    def emit(self, record):
        self.buffer.append(record)
        if self.shouldFlush(record):
            self.flush()

    def flush(self):
        self.buffer.clear()

    def close(self):
        try:
            self.flush()
        finally:
            logging.Handler.close(self)


class MemoryHandler(BufferingHandler):
    def __init__(self, capacity, flushLevel=logging.ERROR, target=None, flushOnClose=True):
        BufferingHandler.__init__(self, capacity)
        self.flushLevel = flushLevel
        self.target = target
        self.flushOnClose = flushOnClose

    def shouldFlush(self, record):
        return len(self.buffer) >= self.capacity or record.levelno >= self.flushLevel

    def setTarget(self, target):
        self.target = target

    def flush(self):
        if self.target:
            for record in self.buffer:
                self.target.handle(record)
            self.buffer.clear()

    def close(self):
        try:
            if self.flushOnClose:
                self.flush()
        finally:
            self.target = None
            self.buffer.clear()
            logging.Handler.close(self)


class QueueHandler(logging.Handler):
    def __init__(self, queue):
        logging.Handler.__init__(self)
        self.queue = queue
        self.listener = None

    def enqueue(self, record):
        self.queue.put_nowait(record)

    def prepare(self, record):
        msg = self.format(record)
        copy = logging.makeLogRecord(dict(record.__dict__))
        copy.message = msg
        copy.msg = msg
        copy.args = None
        copy.exc_info = None
        copy.exc_text = None
        copy.stack_info = None
        return copy

    def emit(self, record):
        try:
            self.enqueue(self.prepare(record))
        except RecursionError:
            raise
        except Exception:
            self.handleError(record)


class QueueListener:
    """There are no real threads: queued records are handled when the listener stops."""

    def __init__(self, queue, *handlers, respect_handler_level=False):
        self.queue = queue
        self.handlers = handlers
        self.respect_handler_level = respect_handler_level
        self._running = False

    def prepare(self, record):
        return record

    def handle(self, record):
        record = self.prepare(record)
        for handler in self.handlers:
            if not self.respect_handler_level or record.levelno >= handler.level:
                handler.handle(record)

    def start(self):
        self._running = True

    def stop(self):
        self._running = False
        while not self.queue.empty():
            record = self.queue.get_nowait()
            if record is not None:
                self.handle(record)

    def enqueue_sentinel(self):
        self.queue.put_nowait(None)

    def __enter__(self):
        self.start()
        return self

    def __exit__(self, *exc):
        self.stop()
