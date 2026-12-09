// P5 end-to-end differential generator. Every case has fresh source, resolution,
// inference, lazy bytecode, native machine code and interpreter state.
#[cfg(feature="jit")]
fn main() {
    use potatolang::{
        interp::yukon::{Interpreter, Options},
        jit::tier::Tiered, vm::yukon as compiler, yukon,
    };
    use ptl_rt::builtins::{Runtime, host::MemoryHost};
    use ptl_vm::Vm;
    let args = std::env::args().collect::<Vec<_>>();
    let count =
        args.windows(2).find(|w|
                    w[0] ==
                        "--count").map_or(1_000_000,
            |w| w[1].parse::<usize>().unwrap());
    let seed =
        args.windows(2).find(|w|
                    w[0] ==
                        "--seed").map_or(0x5035_u64,
            |w| w[1].parse::<u64>().unwrap());
    let mut rng = seed;
    let mut next =
        || { rng ^= rng << 13; rng ^= rng >> 7; rng ^= rng << 17; rng };
    let mut native = 0usize;
    let mut faults = 0usize;
    let mut speed = 0usize;
    let start = std::time::Instant::now();
    for case in 0..count {
        let a = (next() % 2001) as i64 - 1000;
        let b = (next() % 2001) as i64 - 1000;
        let salt = next() % 1000;
        let kind = next() % 18;
        let src =
            match kind {
                0 =>
                    format!("fn f(x, y)\n    return (x + {salt}) * y - x // 3\nend\nprint(f({a}, {b}))\n"),
                1 =>
                    format!("fn f(x: int, y: int) -> tuple[int, int, float]\n    return x // y, x % y, x / y\nend\nprint(f({a}, {}))\n",b%9),
                2 =>
                    format!("fn f(x: int) -> int\n    return ((x << {}) ^ {salt}) & ~x\nend\nprint(f({a}))\n",b%4),
                3 =>
                    format!("fn f(x: int | None) -> int\n    if x is None\n        return {salt}\n    end\n    return x * 7\nend\nprint(f({}))\n",if
                        b%2==0{"None".to_string()}else{a.to_string()}),
                4 =>
                    format!("fn f(var xs: list[int]) -> tuple[list[int], int]\n    var ys = xs\n    ys[0] += {salt}\n    ys.append(xs[-1])\n    return ys, xs[0]\nend\nprint(f([{a}, {b}]))\n"),
                5 =>
                    format!("fn f(x: float, y: float) -> float\n    return (x + y) * 0.5 + x / {}.0\nend\nprint(f({a}.0, {b}.0))\n",salt%9),
                6 =>
                    format!("type Point(x: int, y: int)\nfn f(p: Point) -> tuple[Point, int]\n    var q = p\n    q.x += {salt}\n    return p, q.x * q.y\nend\nprint(f(Point({a}, {b})))\n"),
                7 =>
                    format!("fn f(s: str) -> str\n    print(random.random())\n    return s.upper() + str({salt})\nend\nprint(f(\"spud{a}\"))\n"),
                8 =>
                    format!("fn f(n)\n    var s = {salt}\n    for i in range(n)\n        if i % 3 == 0\n            continue\n        end\n        s += i\n        if s > 2000\n            break\n        end\n    end\n    return s\nend\nprint(f({}))\n",a.abs()%30),
                9 =>
                    format!("fn f(x: int) -> int\n    print(\"case {case}\")\n    return x + {salt}\nend\nprint(f({}))\n",if
                        b%2==0{i64::MAX}else{a}),
                10 =>
                    format!("fn f(xs)\n    return [x * {salt} for x in xs]\nend\nprint(f([{a}, {b}]))\n"),
                14 => format!("fn f(x: float) -> str\n    return str(x)\nend\nprint(f({a}))\n"),
                15 => format!("fn f() -> float\n    return {a}\nend\nprint(f())\n"),
                16 => format!("fn f() -> list[float]\n    return [{a}, {b}.0]\nend\nprint(f())\n"),
                17 => format!("type Point(x: float = {a})\nfn f() -> str\n    return str(Point())\nend\nprint(f())\n"),
                13 => format!("fn f(s: str) -> int\n    let x, y = s.split()\n    return int(x) + int(y)\nend\nprint(f(\"{a} {b}\"))\n"),
                12 => format!("fn f(var xs: list[int]) -> int\n    xs.append({salt})\n    let n = len(xs)\n    print(abs(xs.pop()))\n    return n // (n - 3)\nend\nprint(f([{a}, {b}]))\n"),
                _ =>
                    format!("fn f(n)\n    if n < 2\n        return n + {salt}\n    end\n    return f(n - 1) + f(n - 2)\nend\nprint(f({}))\n",if
                        case%1000==0{18}else{a.abs()%8}),
            };
        let c = yukon::check_typed_program(&src, "fuzz.ptl");
        assert!(c.ok(),"case {case}: {src}\n{:?}",c.diags);
        let mut it =
            Interpreter::new(MemoryHost::default(),
                Options { seed: seed, ..Default::default() });
        let reference =
            it.run_checked(yukon::CheckedProgram {
                    program: c.hir.program.clone(),
                    resolution: c.hir.resolution.clone(),
                    diags: vec![],
                }, &src, "fuzz.ptl");
        let p = compiler::compile_hir(&c.hir, &src, "fuzz.ptl").unwrap();
        for tier in [false, true] {
            let mut vm = Vm::new(&p);
            let t = Tiered::new(&p, &c.hir);
            let stats = t.stats.clone();
            if tier { vm.native = Some(Box::new(t)); }
            let mut rt = Runtime::new(MemoryHost::default(), seed);
            let actual =
                vm.run(&mut rt).map_err(|e| compiler::diagnostic(e, &src));
            assert_eq!(actual,reference,"case {case}, native={tier}\n{src}");
            assert_eq!(rt.host.output,it.runtime.host.output,"case {case}, native={tier}\n{src}");
            if tier {
                let s = stats.borrow();
                native += s.native_calls;
                speed += s.speed_compiles;
            }
        }
        faults += reference.is_err() as usize;
        if (case + 1) % 1000 == 0 {
            println!("{{\"completed\":{},\"native_calls\":{native},\"faults\":{faults},\"speed_compiles\":{speed},\"seconds\":{:.3}}}",case+1,start.elapsed().as_secs_f64());
        }
    }
    println!("{{\"schema\":\"ptl.p5-fuzz/1\",\"programs\":{count},\"seed\":{seed},\"divergences\":0,\"native_calls\":{native},\"faults\":{faults},\"speed_compiles\":{speed},\"seconds\":{:.3}}}",start.elapsed().as_secs_f64());
}
#[cfg(not(feature="jit"))]
fn main() {
    eprintln!("p5_fuzz requires the jit feature");
    std::process::exit(2);
}
