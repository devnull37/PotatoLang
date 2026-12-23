# programs that CPython refuses, and some near them that are right
bad = ['''def f():
    try: raise ExceptionGroup('', [ValueError()])
    except* ValueError: return 1''', '''for x in [1]:
    try: pass
    except* ValueError: break''', '''for x in [1]:
    try: pass
    except* ValueError: continue''', 'x := 1', 'x = y := 1', 'x, y := 1, 2', 'def f(): return x := 1', '[x for x in (y := [1])]', '[x for x in [1] for z in [(y := 1)]]',
    '[(x := 1) for x in [1]]', 'class C:\n    [(y := x) for x in [1]]', 'def f():\n    return [(yield x) for x in [1]]', 'def f():\n    return ((yield x) for x in [1])', 'x = 1\nglobal x',
    'print(x)\nglobal x', 'match 1:\n    case a: pass\n    case b: pass', 'match 1:\n    case _: pass\n    case b: pass', 'match 1:\n    case a | 1: pass', 'match 1:\n    case 1 | a: pass',
    'match 1:\n    case [a, a]: pass', 'match 1:\n    case A(b=1, b=2): pass', 'match 1:\n    case {1: a, 2: a}: pass', 'match 1:\n    case (a as a): pass']
good = ['(x := 1)', 'print(x := 1)', 'x = (y := 1)', '[y := 1, y]', 'if (n := 3) and n: pass', 'match 1:\n    case a if a > 2: pass\n    case b: pass', 'match (1, 2):\n    case [a, 1] | [1, a]: pass',
    'match x := 1:\n    case 1: pass', '[(y := x) for x in [1]]', 'global x\nx = 1', 'def f():\n    return [x for x in (yield)]', '[lambda: (yield) for x in [1]]', '''def f():
    try: pass
    except* ValueError:
        for x in [1]: break
        def g(): return 1''', 'x = [1]\nx[y := 0]', 'while chunk := 0: pass']
for t in bad + good:
    try: compile(t, 'x', 'exec')
    except SyntaxError as e: print('no', e.msg)
    else: print('yes', repr(t))
