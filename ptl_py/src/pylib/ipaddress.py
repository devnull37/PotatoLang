"""IPv4 and IPv6 addresses, networks and interfaces."""
from functools import total_ordering

IPV4LENGTH = 32
IPV6LENGTH = 128


class AddressValueError(ValueError):
    pass


class NetmaskValueError(ValueError):
    pass


def _first_of(address, kind, *args):
    for cls in kind[1:]:
        try:
            return cls(address, *args)
        except (AddressValueError, NetmaskValueError):
            pass
    raise ValueError(f'{address!r} does not appear to be an IPv4 or IPv6 {kind[0]}')


def ip_address(address):
    return _first_of(address, ('address', IPv4Address, IPv6Address))


def ip_network(address, strict=True):
    return _first_of(address, ('network', IPv4Network, IPv6Network), strict)


def ip_interface(address):
    return _first_of(address, ('interface', IPv4Interface, IPv6Interface))


def v4_int_to_packed(address):
    try:
        return address.to_bytes(4, 'big')
    except OverflowError:
        raise ValueError('Address negative or too large for IPv4') from None


def v6_int_to_packed(address):
    try:
        return address.to_bytes(16, 'big')
    except OverflowError:
        raise ValueError('Address negative or too large for IPv6') from None


def _split_optional_netmask(address):
    parts = str(address).split('/')
    if len(parts) > 2:
        raise AddressValueError(f"Only one '/' permitted in {address!r}")
    return parts


def _trailing_zeros(number, bits):
    return bits if number == 0 else min(bits, (~number & (number - 1)).bit_length())


def summarize_address_range(first, last):
    if not (isinstance(first, _BaseAddress) and isinstance(last, _BaseAddress)):
        raise TypeError('first and last must be IP addresses, not networks')
    if first.version != last.version:
        raise TypeError(f'{first} and {last} are not of the same version')
    if first > last:
        raise ValueError('last IP address must be greater than first')
    cls = IPv4Network if first.version == 4 else IPv6Network
    bits = first.max_prefixlen
    low, high = first._ip, last._ip
    while low <= high:
        size = min(_trailing_zeros(low, bits), (high - low + 1).bit_length() - 1)
        yield cls((low, bits - size))
        low += 1 << size
        if low - 1 == cls._ALL_ONES:
            break


def _collapse(networks):
    pending = list(networks)
    by_parent = {}
    while pending:
        net = pending.pop()
        parent = net.supernet()
        other = by_parent.get(parent)
        if other is None:
            by_parent[parent] = net
        elif other != net:
            del by_parent[parent]
            pending.append(parent)
    last = None
    for net in sorted(by_parent.values()):
        if last is not None and last.broadcast_address >= net.broadcast_address:
            continue
        yield net
        last = net


def collapse_addresses(addresses):
    ips, nets = [], []
    seen = None
    for ip in addresses:
        if seen is not None and seen.version != ip.version:
            raise TypeError(f'{ip} and {seen} are not of the same version')
        seen = ip
        if isinstance(ip, _BaseAddress):
            ips.append(ip)
        elif ip._prefixlen == ip.max_prefixlen:
            ips.append(ip.network_address)
        else:
            nets.append(ip)
    ips = sorted(set(ips))
    start = 0
    for i in range(1, len(ips) + 1):
        if i == len(ips) or ips[i]._ip != ips[i - 1]._ip + 1:
            nets.extend(summarize_address_range(ips[start], ips[i - 1]))
            start = i
    return _collapse(nets)


def get_mixed_type_key(obj):
    if isinstance(obj, (_BaseNetwork, _BaseAddress)):
        return obj._get_key()
    return NotImplemented


class _IPAddressBase:
    @property
    def exploded(self):
        return self._explode()

    @property
    def compressed(self):
        return str(self)

    def __int__(self):
        return self._ip

    def _check_int(self, address):
        if address < 0:
            raise AddressValueError(f'{address} (< 0) is not permitted as an IPv{self.version} address')
        if address > self._ALL_ONES:
            raise AddressValueError(f'{address} (>= 2**{self.max_prefixlen}) is not permitted as an IPv{self.version} address')

    def _check_packed(self, address):
        expected = self.max_prefixlen // 8
        if len(address) != expected:
            raise AddressValueError(f'{address!r} (len {len(address)} != {expected}) is not permitted as an IPv{self.version} address')

    @classmethod
    def _netmask_int(cls, prefixlen):
        return cls._ALL_ONES ^ (cls._ALL_ONES >> prefixlen)

    @classmethod
    def _prefix_from_ip_int(cls, ip_int):
        zeros = _trailing_zeros(ip_int, cls.max_prefixlen)
        prefixlen = cls.max_prefixlen - zeros
        if ip_int >> zeros != (1 << prefixlen) - 1:
            raise ValueError('Netmask pattern mixes zeroes & ones')
        return prefixlen

    @classmethod
    def _bad_netmask(cls, text):
        raise NetmaskValueError(f'{text!r} is not a valid netmask') from None

    @classmethod
    def _prefix_from_string(cls, text):
        if not (text.isascii() and text.isdigit()):
            cls._bad_netmask(text)
        prefixlen = int(text)
        if prefixlen > cls.max_prefixlen:
            cls._bad_netmask(text)
        return prefixlen

    @classmethod
    def _prefix_from_mask(cls, text):
        try:
            ip_int = cls._ip_int_from_string(text)
        except AddressValueError:
            cls._bad_netmask(text)
        for value in (ip_int, ip_int ^ cls._ALL_ONES):
            try:
                return cls._prefix_from_ip_int(value)
            except ValueError:
                pass
        cls._bad_netmask(text)

    @classmethod
    def _make_netmask(cls, arg):
        if arg not in cls._netmask_cache:
            if isinstance(arg, int):
                prefixlen = arg
                if not 0 <= prefixlen <= cls.max_prefixlen:
                    cls._bad_netmask(prefixlen)
            else:
                try:
                    prefixlen = cls._prefix_from_string(arg)
                except NetmaskValueError:
                    if cls.version == 6:
                        raise
                    prefixlen = cls._prefix_from_mask(arg)
            cls._netmask_cache[arg] = IPv4Address(cls._netmask_int(prefixlen)) if cls.version == 4 else IPv6Address(cls._netmask_int(prefixlen)), prefixlen
        return cls._netmask_cache[arg]

    @classmethod
    def _split_prefix(cls, address):
        if isinstance(address, (bytes, int)):
            return address, cls.max_prefixlen
        if isinstance(address, tuple):
            if len(address) > 1:
                return address[0], address[1]
            return address[0], cls.max_prefixlen
        parts = _split_optional_netmask(address)
        return parts[0], parts[1] if len(parts) == 2 else cls.max_prefixlen


@total_ordering
class _BaseAddress(_IPAddressBase):
    @property
    def reverse_pointer(self):
        return self._reverse_pointer()

    def __eq__(self, other):
        try:
            return self._ip == other._ip and self.version == other.version
        except AttributeError:
            return NotImplemented

    def __lt__(self, other):
        if not isinstance(other, _BaseAddress):
            return NotImplemented
        if self.version != other.version:
            raise TypeError(f'{self} and {other} are not of the same version')
        return self._ip != other._ip and self._ip < other._ip

    def __add__(self, other):
        if not isinstance(other, int):
            return NotImplemented
        return self.__class__(int(self) + other)

    def __sub__(self, other):
        if not isinstance(other, int):
            return NotImplemented
        return self.__class__(int(self) - other)

    def __repr__(self):
        return f'{self.__class__.__name__}({str(self)!r})'

    def __str__(self):
        return self._string_from_ip_int(self._ip)

    def __hash__(self):
        return hash(hex(int(self._ip)))

    def _get_key(self):
        return self.version, self

    def __format__(self, fmt):
        if not fmt or fmt[-1] == 's':
            return format(str(self), fmt)
        alternate, grouping, base = _spec(fmt)
        if base is None:
            return super().__format__(fmt)
        if base == 'n':
            base = 'b' if self.version == 4 else 'x'
        width = self.max_prefixlen if base == 'b' else self.max_prefixlen // 4
        if grouping:
            width += width // 4 - 1
        if alternate:
            width += 2
        return format(int(self), f'{alternate}0{width}{grouping}{base}')


def _spec(fmt):
    alternate = grouping = ''
    rest = fmt
    if rest.startswith('#'):
        alternate, rest = '#', rest[1:]
    if rest.startswith('_'):
        grouping, rest = '_', rest[1:]
    return alternate, grouping, rest if rest in ('b', 'x', 'X', 'n') else None


@total_ordering
class _BaseNetwork(_IPAddressBase):
    def __repr__(self):
        return f'{self.__class__.__name__}({str(self)!r})'

    def __str__(self):
        return f'{self.network_address}/{self.prefixlen}'

    def hosts(self):
        network = int(self.network_address)
        broadcast = int(self.broadcast_address)
        if self._prefixlen == self.max_prefixlen:
            return [self._address_class(network)]
        if self._prefixlen == self.max_prefixlen - 1:
            return self._span(network, broadcast)
        return self._span(network + 1, broadcast - 1 if self.version == 4 else broadcast)

    def _span(self, first, last):
        cls = self._address_class
        while first <= last:
            yield cls(first)
            first += 1

    def __iter__(self):
        return self._span(int(self.network_address), int(self.broadcast_address))

    def __getitem__(self, n):
        network = int(self.network_address)
        broadcast = int(self.broadcast_address)
        base = network if n >= 0 else broadcast + 1
        if not network <= base + n <= broadcast:
            raise IndexError('address out of range')
        return self._address_class(base + n)

    def __lt__(self, other):
        if not isinstance(other, _BaseNetwork):
            return NotImplemented
        if self.version != other.version:
            raise TypeError(f'{self} and {other} are not of the same version')
        if self.network_address != other.network_address:
            return self.network_address < other.network_address
        if self.netmask != other.netmask:
            return self.netmask < other.netmask
        return False

    def __eq__(self, other):
        try:
            return (self.version == other.version and self.network_address == other.network_address
                    and int(self.netmask) == int(other.netmask))
        except AttributeError:
            return NotImplemented

    def __hash__(self):
        return hash(int(self.network_address) ^ int(self.netmask))

    def __contains__(self, other):
        if self.version != other.version or isinstance(other, _BaseNetwork):
            return False
        return other._ip & self.netmask._ip == self.network_address._ip

    def overlaps(self, other):
        return (self.network_address in other or self.broadcast_address in other
                or other.network_address in self or other.broadcast_address in self)

    @property
    def broadcast_address(self):
        cache = self.__dict__.get('_broadcast')
        if cache is None:
            cache = self._broadcast = self._address_class(int(self.network_address) | int(self.hostmask))
        return cache

    @property
    def hostmask(self):
        return self._address_class(int(self.netmask) ^ self._ALL_ONES)

    @property
    def with_prefixlen(self):
        return f'{self.network_address}/{self._prefixlen}'

    @property
    def with_netmask(self):
        return f'{self.network_address}/{self.netmask}'

    @property
    def with_hostmask(self):
        return f'{self.network_address}/{self.hostmask}'

    @property
    def num_addresses(self):
        return int(self.broadcast_address) - int(self.network_address) + 1

    @property
    def prefixlen(self):
        return self._prefixlen

    def address_exclude(self, other):
        if self.version != other.version:
            raise TypeError(f'{self} and {other} are not of the same version')
        if not isinstance(other, _BaseNetwork):
            raise TypeError(f'{other} is not a network object')
        if not other.subnet_of(self):
            raise ValueError(f'{other} not contained in {self}')
        if other == self:
            return
        other = other.__class__(f'{other.network_address}/{other.prefixlen}')
        low, high = self.subnets()
        while low != other and high != other:
            if other.subnet_of(low):
                yield high
                low, high = low.subnets()
            elif other.subnet_of(high):
                yield low
                low, high = high.subnets()
        yield high if low == other else low

    def compare_networks(self, other):
        if self.version != other.version:
            raise TypeError(f'{self} and {other} are not of the same type')
        for a, b in ((self.network_address, other.network_address), (self.netmask, other.netmask)):
            if a != b:
                return -1 if a < b else 1
        return 0

    def _get_key(self):
        return self.version, self.network_address, self.netmask

    def subnets(self, prefixlen_diff=1, new_prefix=None):
        if self._prefixlen == self.max_prefixlen:
            yield self
            return
        if new_prefix is not None:
            if new_prefix < self._prefixlen:
                raise ValueError('new prefix must be longer')
            if prefixlen_diff != 1:
                raise ValueError('cannot set prefixlen_diff and new_prefix')
            prefixlen_diff = new_prefix - self._prefixlen
        if prefixlen_diff < 0:
            raise ValueError('prefix length diff must be > 0')
        prefixlen = self._prefixlen + prefixlen_diff
        if prefixlen > self.max_prefixlen:
            raise ValueError(f'prefix length diff {new_prefix} is invalid for netblock {self}')
        step = (int(self.hostmask) + 1) >> prefixlen_diff
        x, last = int(self.network_address), int(self.broadcast_address)
        while x <= last:
            yield self.__class__((x, prefixlen))
            x += step

    def supernet(self, prefixlen_diff=1, new_prefix=None):
        if self._prefixlen == 0:
            return self
        if new_prefix is not None:
            if new_prefix > self._prefixlen:
                raise ValueError('new prefix must be shorter')
            if prefixlen_diff != 1:
                raise ValueError('cannot set prefixlen_diff and new_prefix')
            prefixlen_diff = self._prefixlen - new_prefix
        prefixlen = self.prefixlen - prefixlen_diff
        if prefixlen < 0:
            raise ValueError(f'current prefixlen is {self.prefixlen}, cannot have a prefixlen_diff of {prefixlen_diff}')
        return self.__class__((int(self.network_address) & (int(self.netmask) << prefixlen_diff), prefixlen))

    @property
    def is_multicast(self):
        return self.network_address.is_multicast and self.broadcast_address.is_multicast

    @staticmethod
    def _is_subnet_of(a, b):
        try:
            if a.version != b.version:
                raise TypeError(f'{a} and {b} are not of the same version')
            return b.network_address <= a.network_address and b.broadcast_address >= a.broadcast_address
        except AttributeError:
            raise TypeError(f'Unable to test subnet containment between {a} and {b}')

    def subnet_of(self, other):
        return self._is_subnet_of(self, other)

    def supernet_of(self, other):
        return self._is_subnet_of(other, self)

    @property
    def is_reserved(self):
        return self.network_address.is_reserved and self.broadcast_address.is_reserved

    @property
    def is_link_local(self):
        return self.network_address.is_link_local and self.broadcast_address.is_link_local

    @property
    def is_private(self):
        private, exceptions = self._special()
        low, high = self.network_address, self.broadcast_address
        return (any(low in net and high in net for net in private)
                and all(low not in net and high not in net for net in exceptions))

    @property
    def is_global(self):
        return not self.is_private

    @property
    def is_unspecified(self):
        return self.network_address.is_unspecified and self.broadcast_address.is_unspecified

    @property
    def is_loopback(self):
        return self.network_address.is_loopback and self.broadcast_address.is_loopback


class _BaseV4:
    version = 4
    _ALL_ONES = 2**IPV4LENGTH - 1
    max_prefixlen = IPV4LENGTH
    _netmask_cache = {}

    @classmethod
    def _parse_octet(cls, text):
        if not text:
            raise ValueError('Empty octet not permitted')
        if not (text.isascii() and text.isdigit()):
            raise ValueError(f'Only decimal digits permitted in {text!r}')
        if len(text) > 3:
            raise ValueError(f'At most 3 characters permitted in {text!r}')
        if text != '0' and text[0] == '0':
            raise ValueError(f'Leading zeros are not permitted in {text!r}')
        value = int(text, 10)
        if value > 255:
            raise ValueError(f'Octet {value} (> 255) not permitted')
        return value

    @classmethod
    def _ip_int_from_string(cls, text):
        if not text:
            raise AddressValueError('Address cannot be empty')
        octets = text.split('.')
        if len(octets) != 4:
            raise AddressValueError(f'Expected 4 octets in {text!r}')
        try:
            return int.from_bytes(bytes([cls._parse_octet(o) for o in octets]), 'big')
        except ValueError as e:
            raise AddressValueError(f'{e} in {text!r}') from None

    @classmethod
    def _string_from_ip_int(cls, ip_int):
        return '.'.join(map(str, ip_int.to_bytes(4, 'big')))

    def _explode(self):
        return str(self)

    def _reverse_pointer(self):
        return '.'.join(str(self).split('.')[::-1]) + '.in-addr.arpa'


class IPv4Address(_BaseV4, _BaseAddress):
    def __init__(self, address):
        if isinstance(address, int):
            self._check_int(address)
            self._ip = address
            return
        if isinstance(address, bytes):
            self._check_packed(address)
            self._ip = int.from_bytes(address, 'big')
            return
        text = str(address)
        if '/' in text:
            raise AddressValueError(f"Unexpected '/' in {address!r}")
        self._ip = self._ip_int_from_string(text)

    @property
    def packed(self):
        return v4_int_to_packed(self._ip)

    @property
    def is_reserved(self):
        return self in _V4_RESERVED

    @property
    def is_private(self):
        return any(self in net for net in _V4_PRIVATE) and all(self not in net for net in _V4_EXCEPTIONS)

    @property
    def is_global(self):
        return self not in _V4_SHARED and not self.is_private

    @property
    def is_multicast(self):
        return self in _V4_MULTICAST

    @property
    def is_unspecified(self):
        return self._ip == 0

    @property
    def is_loopback(self):
        return self in _V4_LOOPBACK

    @property
    def is_link_local(self):
        return self in _V4_LINKLOCAL

    @property
    def ipv6_mapped(self):
        return IPv6Address(f'::ffff:{self}')


class IPv4Network(_BaseV4, _BaseNetwork):
    _address_class = IPv4Address

    def __init__(self, address, strict=True):
        addr, mask = self._split_prefix(address)
        self.network_address = IPv4Address(addr)
        self.netmask, self._prefixlen = self._make_netmask(mask)
        packed = int(self.network_address)
        if packed & int(self.netmask) != packed:
            if strict:
                raise ValueError(f'{self} has host bits set')
            self.network_address = IPv4Address(packed & int(self.netmask))
        if self._prefixlen == self.max_prefixlen - 1:
            self.hosts = self.__iter__
        elif self._prefixlen == self.max_prefixlen:
            self.hosts = lambda: [IPv4Address(int(self.network_address))]

    def _special(self):
        return _V4_PRIVATE, _V4_EXCEPTIONS

    @property
    def is_global(self):
        return (not (self.network_address in _V4_SHARED and self.broadcast_address in _V4_SHARED)
                and not self.is_private)


class _Interface:
    def _init_interface(self, address, network_class):
        addr, mask = self._split_prefix(address)
        self._ip = self._address_class(addr)._ip
        self.network = network_class((addr, mask), strict=False)
        self.netmask = self.network.netmask
        self._prefixlen = self.network._prefixlen

    @property
    def hostmask(self):
        return self.network.hostmask

    def __str__(self):
        return f'{self._string_from_ip_int(self._ip)}/{self._prefixlen}'

    def __eq__(self, other):
        equal = self._address_class.__eq__(self, other)
        if equal is NotImplemented or not equal:
            return equal
        try:
            return self.network == other.network
        except AttributeError:
            return False

    def __lt__(self, other):
        less = self._address_class.__lt__(self, other)
        if less is NotImplemented:
            return NotImplemented
        try:
            return self.network < other.network or self.network == other.network and less
        except AttributeError:
            return False

    def __hash__(self):
        return hash((self._ip, self._prefixlen, int(self.network.network_address)))

    @property
    def ip(self):
        return self._address_class(self._ip)

    @property
    def with_prefixlen(self):
        return f'{self._string_from_ip_int(self._ip)}/{self._prefixlen}'

    @property
    def with_netmask(self):
        return f'{self._string_from_ip_int(self._ip)}/{self.netmask}'

    @property
    def with_hostmask(self):
        return f'{self._string_from_ip_int(self._ip)}/{self.hostmask}'


class IPv4Interface(_Interface, IPv4Address):
    _address_class = IPv4Address

    def __init__(self, address):
        self._init_interface(address, IPv4Network)


class _BaseV6:
    version = 6
    _ALL_ONES = 2**IPV6LENGTH - 1
    max_prefixlen = IPV6LENGTH
    _netmask_cache = {}

    @classmethod
    def _parse_hextet(cls, text):
        if not (text and all(c in '0123456789abcdefABCDEF' for c in text)):
            raise ValueError(f'Only hex digits permitted in {text!r}')
        if len(text) > 4:
            raise ValueError(f'At most 4 characters permitted in {text!r}')
        return int(text, 16)

    @classmethod
    def _ip_int_from_string(cls, text):
        if not text:
            raise AddressValueError('Address cannot be empty')
        if len(text) > 45:
            shorten = text if len(text) <= 100 else f'{text[:45]}({len(text) - 90} chars elided){text[-45:]}'
            raise AddressValueError(f"At most 45 characters expected in {shorten!r}")
        parts = text.split(':')
        if len(parts) < 3:
            raise AddressValueError(f'At least 3 parts expected in {text!r}')
        if '.' in parts[-1]:
            try:
                v4 = IPv4Address(parts.pop())._ip
            except AddressValueError as e:
                raise AddressValueError(f'{e} in {text!r}') from None
            parts += ['%x' % (v4 >> 16 & 0xFFFF), '%x' % (v4 & 0xFFFF)]
        if len(parts) > 9:
            raise AddressValueError(f'At most 8 colons permitted in {text!r}')
        skip = None
        for i in range(1, len(parts) - 1):
            if not parts[i]:
                if skip is not None:
                    raise AddressValueError(f"At most one '::' permitted in {text!r}")
                skip = i
        if skip is not None:
            before, after = skip, len(parts) - skip - 1
            if not parts[0]:
                before -= 1
                if before:
                    raise AddressValueError(f"Leading ':' only permitted as part of '::' in {text!r}")
            if not parts[-1]:
                after -= 1
                if after:
                    raise AddressValueError(f"Trailing ':' only permitted as part of '::' in {text!r}")
            skipped = 8 - (before + after)
            if skipped < 1:
                raise AddressValueError(f"Expected at most 7 other parts with '::' in {text!r}")
        else:
            if len(parts) != 8:
                raise AddressValueError(f"Exactly 8 parts expected without '::' in {text!r}")
            if not parts[0]:
                raise AddressValueError(f"Leading ':' only permitted as part of '::' in {text!r}")
            if not parts[-1]:
                raise AddressValueError(f"Trailing ':' only permitted as part of '::' in {text!r}")
            before, after, skipped = len(parts), 0, 0
        try:
            value = 0
            for part in parts[:before]:
                value = value << 16 | cls._parse_hextet(part)
            value <<= 16 * skipped
            for part in parts[len(parts) - after:]:
                value = value << 16 | cls._parse_hextet(part)
            return value
        except ValueError as e:
            raise AddressValueError(f'{e} in {text!r}') from None

    @classmethod
    def _string_from_ip_int(cls, ip_int):
        hextets = ['%x' % (ip_int >> s & 0xFFFF) for s in range(112, -16, -16)]
        best = start = length = 0
        best_start = 0
        for i, h in enumerate(hextets):
            if h == '0':
                if not length:
                    start = i
                length += 1
                if length > best:
                    best, best_start = length, start
            else:
                length = 0
        if best > 1:
            end = best_start + best
            if end == len(hextets):
                hextets.append('')
            hextets[best_start:end] = ['']
            if best_start == 0:
                hextets.insert(0, '')
        return ':'.join(hextets)

    def _explode(self):
        ip = self if isinstance(self, _BaseAddress) else self.network_address
        h = '%032x' % ip._ip
        text = ':'.join(h[i:i + 4] for i in range(0, 32, 4))
        if isinstance(self, _BaseNetwork):
            return f'{text}/{self._prefixlen}'
        if isinstance(self, _Interface):
            return f'{text}/{self._prefixlen}'
        return text

    def _reverse_pointer(self):
        return '.'.join(self.exploded[::-1].replace(':', '')) + '.ip6.arpa'

    @staticmethod
    def _split_scope_id(text):
        addr, sep, scope = text.partition('%')
        if not sep:
            return addr, None
        if not scope or '%' in scope:
            raise AddressValueError(f'Invalid IPv6 address: "{text!r}"')
        return addr, scope


class IPv6Address(_BaseV6, _BaseAddress):
    def __init__(self, address):
        self._scope_id = None
        if isinstance(address, int):
            self._check_int(address)
            self._ip = address
            return
        if isinstance(address, bytes):
            self._check_packed(address)
            self._ip = int.from_bytes(address, 'big')
            return
        text = str(address)
        if '/' in text:
            raise AddressValueError(f"Unexpected '/' in {address!r}")
        text, self._scope_id = self._split_scope_id(text)
        self._ip = self._ip_int_from_string(text)

    def __str__(self):
        mapped = self.ipv4_mapped
        text = f'::ffff:{mapped}' if mapped is not None else self._string_from_ip_int(self._ip)
        return f'{text}%{self._scope_id}' if self._scope_id else text

    def __hash__(self):
        return hash((self._ip, self._scope_id))

    def __eq__(self, other):
        equal = _BaseAddress.__eq__(self, other)
        if equal is NotImplemented or not equal:
            return equal
        return self._scope_id == getattr(other, '_scope_id', None)

    def _explode(self):
        mapped = self.ipv4_mapped
        if mapped is not None:
            return f'0000:0000:0000:0000:0000:ffff:{mapped}'
        return _BaseV6._explode(self)

    def _reverse_pointer(self):
        h = '%032x' % self._ip
        return '.'.join(h[::-1]) + '.ip6.arpa'

    @property
    def scope_id(self):
        return self._scope_id

    @property
    def packed(self):
        return v6_int_to_packed(self._ip)

    @property
    def ipv4_mapped(self):
        if self._ip >> 32 != 0xFFFF:
            return None
        return IPv4Address(self._ip & 0xFFFFFFFF)

    @property
    def teredo(self):
        if self._ip >> 96 != 0x20010000:
            return None
        return IPv4Address(self._ip >> 64 & 0xFFFFFFFF), IPv4Address(~self._ip & 0xFFFFFFFF)

    @property
    def sixtofour(self):
        if self._ip >> 112 != 0x2002:
            return None
        return IPv4Address(self._ip >> 80 & 0xFFFFFFFF)

    def _mapped_or(self, name, own):
        mapped = self.ipv4_mapped
        return own() if mapped is None else getattr(mapped, name)

    @property
    def is_multicast(self):
        return self._mapped_or('is_multicast', lambda: self in _V6_MULTICAST)

    @property
    def is_reserved(self):
        return self._mapped_or('is_reserved', lambda: any(self in net for net in _V6_RESERVED))

    @property
    def is_link_local(self):
        return self._mapped_or('is_link_local', lambda: self in _V6_LINKLOCAL)

    @property
    def is_site_local(self):
        return self in _V6_SITELOCAL

    @property
    def is_private(self):
        return self._mapped_or('is_private', lambda: any(self in net for net in _V6_PRIVATE)
                               and all(self not in net for net in _V6_EXCEPTIONS))

    @property
    def is_global(self):
        return self._mapped_or('is_global', lambda: not self.is_private)

    @property
    def is_unspecified(self):
        return self._mapped_or('is_unspecified', lambda: self._ip == 0)

    @property
    def is_loopback(self):
        return self._mapped_or('is_loopback', lambda: self._ip == 1)


class IPv6Network(_BaseV6, _BaseNetwork):
    _address_class = IPv6Address

    def __init__(self, address, strict=True):
        addr, mask = self._split_prefix(address)
        self.network_address = IPv6Address(addr)
        self.netmask, self._prefixlen = self._make_netmask(mask)
        packed = int(self.network_address)
        if packed & int(self.netmask) != packed:
            if strict:
                raise ValueError(f'{self} has host bits set')
            self.network_address = IPv6Address(packed & int(self.netmask))
        if self._prefixlen == self.max_prefixlen - 1:
            self.hosts = self.__iter__
        elif self._prefixlen == self.max_prefixlen:
            self.hosts = lambda: [IPv6Address(int(self.network_address))]

    def _special(self):
        return _V6_PRIVATE, _V6_EXCEPTIONS

    @property
    def is_site_local(self):
        return self.network_address.is_site_local and self.broadcast_address.is_site_local


class IPv6Interface(_Interface, IPv6Address):
    _address_class = IPv6Address

    def __init__(self, address):
        addr, _ = self._split_prefix(address)
        self._init_interface(address, IPv6Network)
        self._scope_id = IPv6Address(addr)._scope_id

    def __str__(self):
        return f'{IPv6Address.__str__(self)}/{self._prefixlen}'

    @property
    def is_unspecified(self):
        return self._ip == 0 and self.network.is_unspecified

    @property
    def is_loopback(self):
        return self._ip == 1 and self.network.is_loopback


def _nets(cls, text):
    return tuple(cls(t) for t in text.split())


_V4_PRIVATE = _nets(IPv4Network, '0.0.0.0/8 10.0.0.0/8 127.0.0.0/8 169.254.0.0/16 172.16.0.0/12 192.0.0.0/24'
                    ' 192.0.0.170/31 192.0.2.0/24 192.168.0.0/16 198.18.0.0/15 198.51.100.0/24 203.0.113.0/24'
                    ' 240.0.0.0/4 255.255.255.255/32')
_V4_EXCEPTIONS = _nets(IPv4Network, '192.0.0.9/32 192.0.0.10/32')
_V4_SHARED, _V4_MULTICAST, _V4_LOOPBACK, _V4_LINKLOCAL, _V4_RESERVED = _nets(
    IPv4Network, '100.64.0.0/10 224.0.0.0/4 127.0.0.0/8 169.254.0.0/16 240.0.0.0/4')
_V6_PRIVATE = _nets(IPv6Network, '::1/128 ::/128 ::ffff:0:0/96 64:ff9b:1::/48 100::/64 2001::/23 2001:db8::/32'
                    ' 2002::/16 3fff::/20 fc00::/7 fe80::/10')
_V6_EXCEPTIONS = _nets(IPv6Network, '2001:1::1/128 2001:1::2/128 2001:3::/32 2001:4:112::/48 2001:20::/28 2001:30::/28')
_V6_MULTICAST, _V6_LINKLOCAL, _V6_SITELOCAL = _nets(IPv6Network, 'ff00::/8 fe80::/10 fec0::/10')
_V6_RESERVED = _nets(IPv6Network, '::/8 100::/8 200::/7 400::/6 800::/5 1000::/4 4000::/3 6000::/3 8000::/3 a000::/3'
                     ' c000::/3 e000::/4 f000::/5 f800::/6 fe00::/9')
