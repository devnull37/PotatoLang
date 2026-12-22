"""Enumerations: Enum, IntEnum, StrEnum, Flag, IntFlag, auto, unique."""

__all__ = ['Enum', 'IntEnum', 'StrEnum', 'Flag', 'IntFlag', 'ReprEnum', 'EnumType', 'EnumMeta',
           'auto', 'unique', 'verify', 'EnumCheck', 'UNIQUE', 'CONTINUOUS', 'NAMED_FLAGS', 'member', 'nonmember']

_Function = type(lambda: None)
_auto_null = object()
_DATA_TYPES = (int, str, float, bytes, tuple, complex, frozenset, bytearray)
Enum = None
Flag = None


class auto:
    """Placeholder for an automatically chosen value."""

    def __init__(self, value=_auto_null):
        self.value = value

    def __or__(self, other):
        return _AutoOp(self, other, 0)

    def __ror__(self, other):
        return _AutoOp(other, self, 0)

    def __and__(self, other):
        return _AutoOp(self, other, 1)

    def __rand__(self, other):
        return _AutoOp(other, self, 1)

    def __xor__(self, other):
        return _AutoOp(self, other, 2)

    def __add__(self, other):
        return _AutoOp(self, other, 3)

    def __repr__(self):
        return 'auto(%s)' % ('_auto_null' if self.value is _auto_null else repr(self.value))


class _AutoOp(auto):
    def __init__(self, left, right, op):
        self.value = _auto_null
        self.left = left
        self.right = right
        self.op = op

    def resolve(self):
        a = self.left
        b = self.right
        if isinstance(a, _AutoOp):
            a = a.resolve()
        elif isinstance(a, auto):
            a = a.value
        if isinstance(b, _AutoOp):
            b = b.resolve()
        elif isinstance(b, auto):
            b = b.value
        op = self.op
        if op == 0:
            return a | b
        if op == 1:
            return a & b
        if op == 2:
            return a ^ b
        return a + b


class member:
    def __init__(self, value):
        self.value = value


class nonmember:
    def __init__(self, value):
        self.value = value


class mappingproxy(dict):
    def __repr__(self):
        return 'mappingproxy(%s)' % dict.__repr__(self)

    def __setitem__(self, key, value):
        raise TypeError("'mappingproxy' object does not support item assignment")


class _Shadowed:
    """A member called `name` or `value`: class access gives it, instance access the field."""

    def __init__(self, attr, obj):
        self.attr = attr
        self.obj = obj

    def __get__(self, instance, owner=None):
        if instance is None:
            return self.obj
        return getattr(instance, self.attr)


def _is_dunder(name):
    return (len(name) > 4 and name[:2] == '__' and name[-2:] == '__'
            and name[2] != '_' and name[-3] != '_')


def _is_sunder(name):
    return (len(name) > 2 and name[0] == '_' and name[-1] == '_'
            and name[1] != '_' and name[-2] != '_')


def _is_descriptor(value):
    if isinstance(value, (_Function, property, classmethod, staticmethod)):
        return True
    return hasattr(value, '__get__') or hasattr(value, '__set__')


def _data_type(bases):
    for base in bases:
        for cls in base.__mro__:
            if cls is object:
                break
            if isinstance(cls, EnumType):
                if cls._member_type_ is not object:
                    return cls._member_type_
                break
            if cls in _DATA_TYPES or issubclass(cls, _DATA_TYPES) or '__new__' in cls.__dict__:
                return cls
    return object


def _enum_method(enum_base, name):
    for cls in enum_base.__mro__:
        if isinstance(cls, EnumType) and name in cls.__dict__:
            return cls.__dict__[name]
    return None


class EnumType(type):
    """Metaclass of Enum."""

    def __new__(mcls, name, bases, ns, /, boundary=None):
        if Enum is None:
            return super().__new__(mcls, name, bases, ns)
        first_enum = None
        for base in bases:
            if isinstance(base, EnumType):
                if base._member_map_:
                    raise TypeError("<enum '%s'> cannot extend %r" % (name, base))
                first_enum = base
        ns = dict(ns)
        ignore = ns.pop('_ignore_', None)
        if ignore is not None:
            if isinstance(ignore, str):
                ignore = ignore.replace(',', ' ').split()
            for key in ignore:
                ns.pop(key, None)
        gnv = ns.get('_generate_next_value_')
        if gnv is not None and not isinstance(gnv, staticmethod):
            ns['_generate_next_value_'] = staticmethod(gnv)
        private = '_%s__' % name
        names = []
        values = []
        for key, value in list(ns.items()):
            if isinstance(value, nonmember):
                ns[key] = value.value
                continue
            if isinstance(value, member):
                value = value.value
            elif (_is_dunder(key) or _is_sunder(key) or key.startswith(private)
                    or _is_descriptor(value)):
                continue
            names.append(key)
            values.append(value)
            del ns[key]
        member_type = _data_type(bases)
        if member_type is not object and first_enum is not None:
            for meth in ('__repr__', '__str__', '__format__'):
                if meth not in ns:
                    found = _enum_method(first_enum, meth)
                    if found is not None:
                        ns[meth] = found
        user_new = ns.get('__new__')
        if user_new is not None:
            if isinstance(user_new, staticmethod):
                user_new = user_new.__func__
            ns['_new_member_'] = staticmethod(user_new)
        cls = super().__new__(mcls, name, bases, ns)
        cls._member_type_ = member_type
        cls._member_map_ = {}
        cls._member_names_ = []
        cls._value2member_map_ = {}
        is_flag = Flag is not None and issubclass(cls, Flag)
        if is_flag:
            cls._flag_mask_ = 0
        new = getattr(cls, '_new_member_', None)
        if new is None and member_type is not object and member_type not in _DATA_TYPES:
            new = member_type.__new__
        last_values = []
        for index, key in enumerate(names):
            value = values[index]
            if isinstance(value, auto):
                value = cls._resolve_auto_(key, value, index, last_values)
                last_values.append(value)
            elif type(value) is tuple and any(isinstance(v, auto) for v in value):
                items = []
                for item in value:
                    if isinstance(item, auto):
                        item = cls._resolve_auto_(key, item, index, last_values)
                        last_values.append(item)
                    items.append(item)
                value = tuple(items)
            else:
                last_values.append(value)
            cls._add_member_(key, value, new, member_type, is_flag)
        return cls

    def _resolve_auto_(cls, key, item, count, last_values):
        if item.value is _auto_null:
            if isinstance(item, _AutoOp):
                item.value = item.resolve()
            else:
                item.value = cls._generate_next_value_(key, 1, count, last_values[:])
        return item.value

    def _add_member_(cls, key, value, new, member_type, is_flag):
        args = value if isinstance(value, tuple) else (value,)
        if member_type is tuple:
            args = (args,)
        if new is not None:
            obj = new(cls, *args)
        elif member_type is object:
            obj = object.__new__(cls)
        else:
            obj = member_type.__new__(cls, *args)
        if not hasattr(obj, '_value_'):
            obj._value_ = value if member_type is object else member_type(*args)
        value = obj._value_
        value_map = cls._value2member_map_
        canonical = None
        try:
            canonical = value_map.get(value)
        except TypeError:
            for other in cls._member_map_.values():
                if other._value_ == value:
                    canonical = other
                    break
        if canonical is not None:
            obj = canonical
        else:
            obj._name_ = key
            obj.__objclass__ = cls
            obj.__init__(*args)
        if key == 'name' or key == 'value':
            setattr(cls, key, _Shadowed('_%s_' % key, obj))
        else:
            setattr(cls, key, obj)
        cls._member_map_[key] = obj
        if canonical is None:
            try:
                value_map[value] = obj
            except TypeError:
                pass
            if is_flag:
                if not isinstance(value, int):
                    raise TypeError('Flag value must be int')
                cls._flag_mask_ |= value
                if value > 0 and not value & (value - 1):
                    cls._member_names_.append(key)
            else:
                cls._member_names_.append(key)

    def __call__(cls, value, names=None, *, module=None, qualname=None, type=None, start=1):
        if names is not None:
            return cls._create_(value, names, module, qualname, type, start)
        return cls._lookup_(value)

    def _lookup_(cls, value):
        if type(value) is cls:
            return value
        try:
            return cls._value2member_map_[value]
        except KeyError:
            pass
        except TypeError:
            for obj in cls._member_map_.values():
                if obj._value_ == value:
                    return obj
        if not cls._member_map_:
            raise TypeError('%r has no members' % cls)
        result = cls._missing_(value)
        if isinstance(result, cls):
            return result
        if result is None:
            raise ValueError('%r is not a valid %s' % (value, cls.__qualname__))
        raise TypeError('error in %s._missing_: returned %r instead of None or a valid member'
                        % (cls.__name__, result))

    def _create_(cls, class_name, names, module, qualname, data_type, start):
        bases = (cls,) if data_type is None else (data_type, cls)
        if isinstance(names, str):
            names = names.replace(',', ' ').split()
        if isinstance(names, (tuple, list)) and names and isinstance(names[0], str):
            generate = cls._generate_next_value_
            pairs = []
            last_values = []
            for count, name in enumerate(names):
                value = generate(name, start, count, last_values[:])
                last_values.append(value)
                pairs.append((name, value))
        elif hasattr(names, 'keys'):
            pairs = [(k, names[k]) for k in names]
        else:
            pairs = list(names)
        ns = {'__module__': module or '__main__'}
        if qualname is not None:
            ns['__qualname__'] = qualname
        for name, value in pairs:
            ns[name] = value
        return cls.__class__(class_name, bases, ns)

    def __iter__(cls):
        mapping = cls._member_map_
        return iter([mapping[n] for n in cls._member_names_])

    def __reversed__(cls):
        mapping = cls._member_map_
        return iter([mapping[n] for n in cls._member_names_[::-1]])

    def __len__(cls):
        return len(cls._member_names_)

    def __bool__(cls):
        return True

    def __getitem__(cls, name):
        return cls._member_map_[name]

    def __contains__(cls, value):
        if isinstance(value, cls):
            return True
        try:
            if value in cls._value2member_map_:
                return True
        except TypeError:
            pass
        if Flag is not None and issubclass(cls, Flag) and isinstance(value, int):
            return 0 <= value and not value & ~cls._flag_mask_
        return any(obj._value_ == value for obj in cls._member_map_.values())

    def __repr__(cls):
        if Flag is not None and issubclass(cls, Flag):
            return '<flag %r>' % cls.__name__
        return '<enum %r>' % cls.__name__

    def __setattr__(cls, name, value):
        members = cls.__dict__.get('_member_map_')
        if members and name in members:
            raise AttributeError('cannot reassign member %r' % name)
        type.__setattr__(cls, name, value)

    def __delattr__(cls, name):
        members = cls.__dict__.get('_member_map_')
        if members and name in members:
            raise AttributeError('%r cannot delete member %r.' % (cls.__name__, name))
        type.__delattr__(cls, name)

    @property
    def __members__(cls):
        return mappingproxy(cls._member_map_)


EnumMeta = EnumType


class Enum(metaclass=EnumType):
    """Base class of enumerations."""

    def __init__(self, *args, **kwds):
        pass

    def __repr__(self):
        return '<%s.%s: %r>' % (self.__class__.__name__, self._name_, self._value_)

    def __str__(self):
        return '%s.%s' % (self.__class__.__name__, self._name_)

    def __format__(self, format_spec):
        return format(str(self), format_spec)

    def __hash__(self):
        return hash(self._name_)

    def __copy__(self):
        return self

    def __deepcopy__(self, memo):
        return self

    @property
    def name(self):
        return self._name_

    @name.setter
    def name(self, value):
        raise AttributeError("<enum 'Enum'> cannot set attribute 'name'")

    @property
    def value(self):
        return self._value_

    @value.setter
    def value(self, new_value):
        raise AttributeError("<enum 'Enum'> cannot set attribute 'value'")

    @staticmethod
    def _generate_next_value_(name, start, count, last_values):
        if not last_values:
            return start
        try:
            return sorted(last_values).pop() + 1
        except TypeError:
            raise TypeError('unable to sort non-numeric values')

    @classmethod
    def _missing_(cls, value):
        return None


Enum._member_map_ = {}
Enum._member_names_ = []
Enum._value2member_map_ = {}
Enum._member_type_ = object


class ReprEnum(Enum):
    pass


class IntEnum(int, ReprEnum):
    def __str__(self):
        return str(self._value_)

    def __format__(self, format_spec):
        return format(self._value_, format_spec)


class StrEnum(str, ReprEnum):
    def __new__(cls, *values):
        if len(values) == 1 and not isinstance(values[0], str):
            raise TypeError('%r is not a string' % (values[0],))
        value = str(*values)
        obj = str.__new__(cls, value)
        obj._value_ = value
        return obj

    def __str__(self):
        return self._value_

    def __format__(self, format_spec):
        return format(self._value_, format_spec)

    @staticmethod
    def _generate_next_value_(name, start, count, last_values):
        return name.lower()


def _bits(value, width):
    if value >= 0:
        sign = '0b0'
        digits = bin(value)[2:]
    else:
        sign = '0b1'
        ceiling = 1 << value.bit_length()
        digits = bin((~value ^ (ceiling - 1)) + ceiling)[3:]
    if len(digits) < width:
        digits = (sign[-1] * width + digits)[-width:]
    return '%s %s' % (sign, digits)


class Flag(Enum):
    """Members support the bit operators."""

    @staticmethod
    def _generate_next_value_(name, start, count, last_values):
        if not count:
            return 1 if start is None else start
        last = max(last_values)
        if not isinstance(last, int):
            raise TypeError('invalid flag value %r' % last)
        return 1 << last.bit_length()

    @classmethod
    def _missing_(cls, value):
        if not isinstance(value, int):
            raise ValueError('%r is not a valid %s' % (value, cls.__qualname__))
        mask = cls._flag_mask_
        all_bits = (1 << mask.bit_length()) - 1
        strict = not issubclass(cls, int)
        if value < 0:
            if strict and value < -(all_bits + 1):
                bad = True
            else:
                bad = False
                value &= mask if strict else all_bits
                found = cls._value2member_map_.get(value)
                if found is not None:
                    return found
        else:
            bad = strict and value & ~mask
        if bad:
            width = max(value.bit_length(), mask.bit_length())
            raise ValueError('%r invalid value %r\n    given %s\n  allowed %s'
                             % (cls, value, _bits(value, width), _bits(mask, width)))
        if issubclass(cls, int):
            obj = int.__new__(cls, value)
        else:
            obj = object.__new__(cls)
        obj._value_ = value
        names = []
        rest = value
        mapping = cls._member_map_
        for n in cls._member_names_:
            bit = mapping[n]._value_
            if rest & bit:
                names.append(n)
                rest &= ~bit
        if rest:
            for n, other in mapping.items():
                bit = other._value_
                if bit and bit & rest == bit:
                    names.append(n)
                    rest &= ~bit
        if rest and names:
            names.append(str(rest))
        obj._name_ = '|'.join(names) if names else None
        cls._value2member_map_[value] = obj
        return obj

    def __repr__(self):
        if self._name_ is None:
            return '<%s: %r>' % (self.__class__.__name__, self._value_)
        return '<%s.%s: %r>' % (self.__class__.__name__, self._name_, self._value_)

    def __str__(self):
        if self._name_ is None:
            return '%s(%r)' % (self.__class__.__name__, self._value_)
        return '%s.%s' % (self.__class__.__name__, self._name_)

    def __contains__(self, other):
        if not isinstance(other, self.__class__):
            raise TypeError("unsupported operand type(s) for 'in': %r and %r"
                            % (type(other).__qualname__, self.__class__.__qualname__))
        return other._value_ & self._value_ == other._value_

    def __iter__(self):
        cls = self.__class__
        value = self._value_
        mapping = cls._member_map_
        return iter([mapping[n] for n in cls._member_names_ if mapping[n]._value_ & value])

    def __len__(self):
        return bin(self._value_).count('1')

    def __bool__(self):
        return bool(self._value_)

    def __or__(self, other):
        if not isinstance(other, self.__class__):
            return NotImplemented
        return self.__class__(self._value_ | other._value_)

    def __and__(self, other):
        if not isinstance(other, self.__class__):
            return NotImplemented
        return self.__class__(self._value_ & other._value_)

    def __xor__(self, other):
        if not isinstance(other, self.__class__):
            return NotImplemented
        return self.__class__(self._value_ ^ other._value_)

    def __invert__(self):
        return self.__class__(self.__class__._flag_mask_ & ~self._value_)

    __ror__ = __or__
    __rand__ = __and__
    __rxor__ = __xor__


class IntFlag(int, Flag):
    def __str__(self):
        return str(self._value_)

    def __format__(self, format_spec):
        return format(self._value_, format_spec)

    def __or__(self, other):
        if not isinstance(other, int):
            return NotImplemented
        return self.__class__(self._value_ | int(other))

    def __and__(self, other):
        if not isinstance(other, int):
            return NotImplemented
        return self.__class__(self._value_ & int(other))

    def __xor__(self, other):
        if not isinstance(other, int):
            return NotImplemented
        return self.__class__(self._value_ ^ int(other))

    __ror__ = __or__
    __rand__ = __and__
    __rxor__ = __xor__
    __invert__ = Flag.__invert__


class EnumCheck(StrEnum):
    CONTINUOUS = 'no skipped integer values'
    NAMED_FLAGS = 'multi-flag aliases may not contain unnamed flags'
    UNIQUE = 'one name per value'


CONTINUOUS, NAMED_FLAGS, UNIQUE = EnumCheck.CONTINUOUS, EnumCheck.NAMED_FLAGS, EnumCheck.UNIQUE


def verify(*checks):
    """Class decorator: check the members of an enumeration."""
    def check(enumeration):
        name = enumeration.__name__
        flag = issubclass(enumeration, Flag)
        for kind in checks:
            if kind == UNIQUE:
                duplicates = [(n, m._name_) for n, m in enumeration._member_map_.items() if n != m._name_]
                if duplicates:
                    details = ', '.join(['%s -> %s' % pair for pair in duplicates])
                    raise ValueError('aliases found in %r: %s' % (enumeration, details))
            elif kind == CONTINUOUS:
                values = set(m._value_ for m in enumeration)
                if len(values) < 2:
                    continue
                low, high = min(values), max(values)
                if flag:
                    missing = [1 << i for i in range(low.bit_length(), high.bit_length()) if 1 << i not in values]
                    kind_name = 'flag'
                else:
                    missing = [i for i in range(low + 1, high) if i not in values]
                    kind_name = 'enum'
                if missing:
                    raise ValueError('invalid %s %r: missing values %s' % (kind_name, name, ', '.join(map(str, missing))[:256]))
            elif kind == NAMED_FLAGS:
                named = 0
                for m in enumeration:
                    named |= m._value_
                bad, unnamed = [], 0
                for n, m in enumeration._member_map_.items():
                    rest = m._value_ & ~named
                    if n != m._name_ and rest:
                        bad.append(n)
                        unnamed |= rest
                if bad:
                    aliases = 'alias %s is missing' % bad[0] if len(bad) == 1 else 'aliases %s and %s are missing' % (', '.join(bad[:-1]), bad[-1])
                    raise ValueError('invalid Flag %r: %s values %#x [use enum.show_flag_values(value) for details]' % (name, aliases, unnamed))
        return enumeration
    return check


def unique(enumeration):
    """Class decorator: forbid aliases."""
    duplicates = [(name, obj._name_) for name, obj in enumeration._member_map_.items()
                  if name != obj._name_]
    if duplicates:
        details = ', '.join(['%s -> %s' % pair for pair in duplicates])
        raise ValueError('duplicate values found in %r: %s' % (enumeration, details))
    return enumeration
