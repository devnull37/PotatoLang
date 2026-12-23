from shop import leak, spin


def prop_spin(n: int):
    spin(n)


def prop_leak(n: int):
    leak(n)


def prop_big(n: int):
    if n > 2:
        'a' * 10 ** 9


def prop_no_annotation(n):
    pass


def prop_no_input(n: int):
    from ptl_verify import assume
    assume(False)
