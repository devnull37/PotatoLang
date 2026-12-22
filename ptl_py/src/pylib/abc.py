"""Abstract base classes."""
import _abc


def abstractmethod(function):
    function.__isabstractmethod__ = True
    return function


def abstractclassmethod(function):
    function.__isabstractmethod__ = True
    return classmethod(function)


def abstractstaticmethod(function):
    function.__isabstractmethod__ = True
    return staticmethod(function)


def abstractproperty(function):
    function.__isabstractmethod__ = True
    return property(function)


class ABCMeta(type):
    """Metaclass of abstract base classes."""

    def __new__(mcls, name, bases, ns, /, **kwargs):
        cls = super().__new__(mcls, name, bases, ns, **kwargs)
        _abc.init(cls)
        return cls

    def register(cls, subclass):
        if not isinstance(subclass, type):
            raise TypeError('Can only register classes')
        if not cls.__subclasscheck__(subclass):
            if subclass in cls.__mro__:
                raise RuntimeError('Refusing to create an inheritance cycle')
            cls._abc_registry.append(subclass)
        return subclass

    def __instancecheck__(cls, instance):
        check = _abc.check if type(cls) is ABCMeta else type(cls).__subclasscheck__
        return check(cls, type(instance))

    def __subclasscheck__(cls, subclass):
        return _abc.check(cls, subclass)


class ABC(metaclass=ABCMeta):
    pass


def update_abstractmethods(cls):
    if hasattr(cls, '__abstractmethods__'):
        cls.__abstractmethods__ = _abc.names(cls)
    return cls


def get_cache_token():
    return 0
