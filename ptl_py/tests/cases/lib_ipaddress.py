import ipaddress
from ipaddress import (IPv4Address, IPv4Interface, IPv4Network, IPv6Address, IPv6Interface, IPv6Network,
                       ip_address, ip_interface, ip_network)


def show(fn):
    try:
        r = fn()
        if not isinstance(r, (str, bytes, int, float, type(None), bool, tuple, list)):
            print(repr(r), str(r))
        else:
            print(repr(r))
    except Exception as e:
        print('!', type(e).__name__, e)


ADDR = ['0.0.0.0', '1.2.3.4', '10.1.2.3', '127.0.0.1', '169.254.3.4', '172.31.255.1', '192.0.0.9', '192.0.0.8',
        '192.168.1.1', '100.64.0.1', '224.0.0.5', '240.1.1.1', '255.255.255.255', '8.8.8.8', '198.19.1.1',
        '::', '::1', 'fe80::1', 'fec0::1', 'ff02::2', '2001:db8::1', '2001:0:4136:e378:8000:63bf:3fff:fdd2',
        '2002:c000:204::', '::ffff:192.168.1.1', '::ffff:8.8.8.8', 'fc00::5', '2001:4860:4860::8888',
        '1:0:0:2:0:0:0:3', '1:0:0:0:2:0:0:3', '0:0:1::', '3fff::1', '64:ff9b:1::1', '2001:1::1']
PROPS = ['version', 'max_prefixlen', 'compressed', 'exploded', 'packed', 'reverse_pointer', 'is_private', 'is_global',
         'is_multicast', 'is_loopback', 'is_link_local', 'is_reserved', 'is_unspecified']
for text in ADDR:
    a = ip_address(text)
    print(repr(a), str(a), int(a))
    print([getattr(a, p) for p in PROPS])
    if a.version == 6:
        show(lambda: (a.ipv4_mapped, a.sixtofour, a.teredo, a.scope_id, a.is_site_local))
    else:
        show(lambda: a.ipv6_mapped)
    print(format(a, ''), format(a, 'x'), format(a, '#b'), format(a, '_X'), format(a, 'n'), format(a, '30s'), f'{a!s:>20}')
    show(lambda: format(a, '>45'))

z = ip_address('fe80::1%eth0')
print(repr(z), str(z), z.scope_id, z == ip_address('fe80::1%eth0'), z == ip_address('fe80::1'), z.packed)
show(lambda: ip_address('fe80::1%25%x'))

BAD = ['', 'a', '1.2.3', '1.2.3.4.5', '1.2.3.256', '01.2.3.4', '1.2.3.-1', '1.2..4', '1.2.3.4444', '1.2.3.4/8',
       ':', ':::', '1::2::3', '1:2:3:4:5:6:7', '1:2:3:4:5:6:7:8:9', ':1::2', '1::2:', 'gggg::', '12345::',
       '1:2:3:4:5:6:7:1.2.3.4', '::1.2.3', 'fe80::1%', 'a' * 60]
for text in BAD:
    show(lambda: ip_address(text))
    show(lambda: IPv4Address(text))
    show(lambda: IPv6Address(text))
for bad in [-1, 2**32, 2**128, b'abc', b'abcd', b'0123456789abcdef', 1.5, None]:
    show(lambda: ip_address(bad))
    show(lambda: IPv4Address(bad))
    show(lambda: IPv6Address(bad))

NETS = ['0.0.0.0/0', '10.0.0.0/8', '192.168.1.0/24', '192.168.1.0/255.255.255.0', '192.168.1.0/0.0.0.255',
        '192.168.1.7/32', '192.168.1.8/31', '172.16.0.0/12', '100.64.0.0/10', '224.0.0.0/4', '192.0.0.0/24',
        '::/0', '2001:db8::/32', 'fe80::/64', 'ff00::/8', '2001:db8::1/128', '2001:db8::/127', 'fc00::/7',
        '192.168.1.1/24', '1.2.3.4/33', '1.2.3.0/255.0.255.0', '1.2.3.0/x', '1.2.3.0//24', '2001:db8::/255.0.0.0']
for text in NETS:
    show(lambda: ip_network(text))
    try:
        n = ip_network(text, strict=False)
    except Exception as e:
        print('!', type(e).__name__, e)
        continue
    print(n, n.network_address, n.broadcast_address, n.netmask, n.hostmask, n.prefixlen, n.num_addresses)
    print(n.with_prefixlen, n.with_netmask, n.with_hostmask, n.compressed, n.exploded)
    print([getattr(n, p) for p in ['is_private', 'is_global', 'is_multicast', 'is_loopback', 'is_link_local',
                                   'is_reserved', 'is_unspecified']])
    hosts = n.hosts()
    print(type(hosts).__name__ if isinstance(hosts, list) else 'gen', [str(h) for _, h in zip(range(3), hosts)])
    print(str(n[0]), str(n[-1]), str(n.supernet()), [str(s) for _, s in zip(range(3), n.subnets())])

a = ip_network('192.168.0.0/24')
b = ip_network('192.168.0.128/25')
c = ip_network('10.0.0.0/8')
show(lambda: (b.subnet_of(a), a.supernet_of(b), a.overlaps(b), a.overlaps(c), a.compare_networks(b), b < a, a < b))
show(lambda: sorted([b, a, c]))
show(lambda: list(a.address_exclude(ip_network('192.168.0.64/28'))))
show(lambda: list(a.subnets(new_prefix=27)))
show(lambda: list(a.subnets(prefixlen_diff=3)))
show(lambda: a.supernet(new_prefix=16))
show(lambda: a.supernet(prefixlen_diff=30))
show(lambda: a.supernet(new_prefix=30))
show(lambda: list(a.subnets(new_prefix=20)))
show(lambda: a[256])
show(lambda: ip_address('192.168.0.5') in a)
show(lambda: ip_interface('192.168.0.5/24') in a)
show(lambda: b in a)
show(lambda: ip_address('::1') in a)
show(lambda: list(ipaddress.summarize_address_range(IPv4Address('10.0.0.1'), IPv4Address('10.0.0.20'))))
show(lambda: list(ipaddress.summarize_address_range(IPv4Address('10.0.0.5'), IPv4Address('10.0.0.1'))))
show(lambda: list(ipaddress.summarize_address_range(IPv4Address('10.0.0.5'), IPv6Address('::1'))))
show(lambda: list(ipaddress.summarize_address_range(IPv6Address('::'), IPv6Address('::ff'))))
show(lambda: list(ipaddress.collapse_addresses([ip_network('192.168.0.0/25'), ip_network('192.168.0.128/25'),
                                                 ip_address('192.168.1.1'), ip_address('192.168.1.0'),
                                                 ip_network('10.0.0.1/32')])))
show(lambda: list(ipaddress.collapse_addresses([ip_address('::1'), ip_address('1.1.1.1')])))
show(lambda: (ipaddress.v4_int_to_packed(5), ipaddress.v6_int_to_packed(5)))
x = ip_address('10.0.0.1')
show(lambda: x + 300)
show(lambda: x - 2)
show(lambda: x - 2**33)
show(lambda: x < ip_address('::1'))
show(lambda: x == ip_address('10.0.0.1'))
show(lambda: x == 167772161)
show(lambda: x < a)
show(lambda: (hash(x) == hash(ip_address('10.0.0.1')), len({x, ip_address('10.0.0.1'), a, b, a})))
show(lambda: sorted([ip_address('::1'), x], key=ipaddress.get_mixed_type_key))
show(lambda: max(ip_address(s) for s in ['1.1.1.1', '9.9.9.9', '2.2.2.2']))
for text in ['192.168.1.5/24', '10.0.0.1', '2001:db8::5/64', 'fe80::2%en0/64']:
    i = ip_interface(text)
    print(repr(i), str(i), i.ip, i.network, i.netmask, i.hostmask, i.with_prefixlen, i.with_netmask, i.with_hostmask)
    print(i == ip_interface(text), i == i.ip, i.is_private, i.version, int(i) > 0, i.exploded)
show(lambda: IPv4Interface('1.2.3.4/24') < IPv4Interface('1.2.3.5/24'))
show(lambda: IPv6Interface('::1').is_loopback)
show(lambda: IPv4Network((3232235776, 24)))
show(lambda: IPv6Network(('2001:db8::', 48)))
show(lambda: IPv4Network(IPv4Address('1.2.3.4')))
show(lambda: isinstance(ip_interface('1.1.1.1'), IPv4Address))
print(IPv4Network('192.168.0.0/30').num_addresses, [str(h) for h in IPv4Network('192.168.0.0/30')])
