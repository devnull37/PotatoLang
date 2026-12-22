"""`logging.config.dictConfig`."""
import importlib
import logging
import logging.handlers
import sys

__all__ = ['dictConfig']


def _resolve(name):
    """The object a dotted name stands for."""
    parts = name.split('.')
    found = importlib.import_module(parts[0])
    used = parts[0]
    for part in parts[1:]:
        used += '.' + part
        try:
            found = getattr(found, part)
        except AttributeError:
            found = importlib.import_module(used)
    return found


def _convert(value):
    if isinstance(value, str) and value.startswith('ext://'):
        return _resolve(value[6:])
    return value


def _custom(config):
    config = dict(config)
    factory = config.pop('()')
    if not callable(factory):
        factory = _resolve(factory)
    attributes = config.pop('.', {})
    result = factory(**{k: _convert(v) for k, v in config.items()})
    for name, value in attributes.items():
        setattr(result, name, value)
    return result


def _formatter(config):
    if '()' in config:
        return _custom(config)
    cls = _resolve(config['class']) if 'class' in config else logging.Formatter
    return cls(config.get('format'), config.get('datefmt'), config.get('style', '%'))


def _filter(config):
    if '()' in config:
        return _custom(config)
    return logging.Filter(config.get('name', ''))


def _handler(config, formatters, filters, handlers):
    config = dict(config)
    formatter = config.pop('formatter', None)
    level = config.pop('level', None)
    names = config.pop('filters', None)
    if '()' in config:
        result = _custom(config)
    else:
        cls = _resolve(config.pop('class'))
        kwargs = {k: _convert(v) for k, v in config.items() if k != '.'}
        if 'target' in kwargs:
            kwargs['target'] = handlers[kwargs['target']]
        result = cls(**kwargs)
        for name, value in config.get('.', {}).items():
            setattr(result, name, value)
    if formatter is not None:
        result.setFormatter(formatters[formatter])
    if level is not None:
        result.setLevel(level)
    for name in names or ():
        result.addFilter(filters[name])
    return result


def _logger(logger, config, handlers, filters):
    if 'level' in config:
        logger.setLevel(config['level'])
    for handler in logger.handlers[:]:
        logger.removeHandler(handler)
    for name in config.get('handlers', ()):
        logger.addHandler(handlers[name])
    for name in config.get('filters', ()):
        logger.addFilter(filters[name])


def dictConfig(config):
    if 'version' not in config:
        raise ValueError("dictionary doesn't specify a version")
    if config['version'] != 1:
        raise ValueError('Unsupported version: %s' % config['version'])
    formatters = {}
    for name, spec in config.get('formatters', {}).items():
        try:
            formatters[name] = _formatter(spec)
        except Exception as e:
            raise ValueError('Unable to configure formatter %r' % name) from e
    filters = {name: _filter(spec) for name, spec in config.get('filters', {}).items()}
    specs = config.get('handlers', {})
    handlers = {}
    # a handler with a target comes after the others
    for name in sorted(specs, key=lambda n: ('target' in specs[n], n)):
        try:
            handlers[name] = _handler(specs[name], formatters, filters, handlers)
            handlers[name].name = name
        except Exception as e:
            raise ValueError('Unable to configure handler %r' % name) from e
    root = logging.getLogger()
    named = config.get('loggers', {})
    old = list(root.manager.loggerDict)
    for name, spec in named.items():
        logger = logging.getLogger(name)
        logger.disabled = False
        logger.propagate = spec.get('propagate', True)
        _logger(logger, spec, handlers, filters)
    if config.get('disable_existing_loggers', True):
        for name in old:
            if name not in named:
                logger = logging.getLogger(name)
                if any(name.startswith(n + '.') for n in named):
                    # a child of a configured logger follows its parent
                    logger.setLevel(logging.NOTSET)
                    logger.handlers = []
                    logger.propagate = True
                else:
                    logger.disabled = True
    if 'root' in config:
        _logger(root, config['root'], handlers, filters)
