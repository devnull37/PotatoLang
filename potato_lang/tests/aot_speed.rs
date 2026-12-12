//! Wave-2 C-AOT optimization correctness, codegen shape, and `.py` baking parity tests.
#![cfg(feature = "jit")]
use std::{path::PathBuf, process::Command};

fn scratch(name: &str) -> PathBuf {
    let root = std::env::var_os("TMPDIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_TARGET_TMPDIR")));
    let path = root.join(format!("aot-speed-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&path).unwrap();
    path
}

fn runtime_archive() -> PathBuf {
    let libdir = std::env::current_exe().unwrap().parent().unwrap().to_path_buf();
    std::fs::read_dir(libdir)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.file_name().is_some_and(|n| {
                let s = n.to_string_lossy();
                s.starts_with("libpotatolang-") && s.ends_with(".a")
            })
        })
        .max_by_key(|p| std::fs::metadata(p).unwrap().modified().unwrap())
        .unwrap()
}

fn parity_ext(source: &str, name: &str, ext: &str) {
    let dir = scratch(name);
    let input = dir.join(format!("source.{ext}"));
    let binary = dir.join("program");
    std::fs::write(&input, source).unwrap();
    let potato = env!("CARGO_BIN_EXE_potato");
    let rt = runtime_archive();

    let baked = Command::new("nice")
        .env("PTL_AOT_RUNTIME", &rt)
        .args(["-n", "10", potato, "bake"])
        .arg(&input)
        .args(["--to", "exe", "-o"])
        .arg(&binary)
        .output()
        .unwrap();
    assert!(
        baked.status.success(),
        "bake failed for {name}:\n{}",
        String::from_utf8_lossy(&baked.stderr)
    );

    let vm = Command::new("nice")
        .args(["-n", "10", potato, "run"])
        .arg(&input)
        .args(["--tier", "vm"])
        .output()
        .unwrap();
    let aot = Command::new("nice")
        .args(["-n", "10"])
        .arg(&binary)
        .output()
        .unwrap();

    assert_eq!(
        vm.status.code(),
        aot.status.code(),
        "exit code mismatch for {name}\nVM stderr: {}\nAOT stderr: {}",
        String::from_utf8_lossy(&vm.stderr),
        String::from_utf8_lossy(&aot.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&vm.stdout),
        String::from_utf8_lossy(&aot.stdout),
        "stdout mismatch for {name}"
    );
    let _ = std::fs::remove_dir_all(dir);
}

fn parity(source: &str, name: &str) {
    parity_ext(source, name, "ptl");
}

#[test]
fn binary_trees_region_reuse_and_proven_specialization() {
    let src = "\
fn check(tree, i: int) -> int
    if i >= len(tree)
        return 0
    end
    return tree[i] + check(tree, i * 2 + 1) + check(tree, i * 2 + 2)
end
fn work(depth: int, iterations: int) -> int
    var total = 0
    for k in range(iterations)
        let tree = [1] * ((1 << (depth + 1)) - 1)
        total += check(tree, 0)
    end
    return total
end
print(work(8, 12))
";
    let emitted = potatolang::backends::c::emit(src, "bt.ptl").unwrap();
    assert!(emitted.code.contains("fn0p("), "expected proven tree specialization fn0p");
    assert!(emitted.code.contains("memcmp("), "expected scalar ListRepeat region reuse");
    parity(src, "bt-fast");

    // Overflowing element MUST NOT dispatch to fn0p and must match VM overflow fault.
    let ov = "\
fn check(tree, i: int) -> int
    if i >= len(tree)
        return 0
    end
    return tree[i] + check(tree, i * 2 + 1) + check(tree, i * 2 + 2)
end
print(check([9223372036854775807, 1, 1], 0))
";
    parity(ov, "bt-overflow");

    // Scalar repeat whose value changes per iteration must not serve stale region data.
    let varying = "\
fn work(n: int) -> int
    var s = 0
    for k in range(n)
        let xs = [k + 1] * 16
        s += xs[0] + xs[15]
    end
    return s
end
print(work(10))
";
    parity(varying, "bt-varying-fill");
}

#[test]
fn modular_affine_and_batched_reductions_match_vm() {
    let affine_mod = "\
fn work(n: int) -> int
    var acc = 0
    for i in range(n)
        acc = (acc + i * 7) % 1000003
    end
    return acc
end
print(work(0), work(1), work(9), work(50000))
";
    let emitted = potatolang::backends::c::emit(affine_mod, "modaff.ptl").unwrap();
    assert!(emitted.code.contains("tri"), "expected modular affine closed form");
    parity(affine_mod, "mod-affine");

    // Non-affine modular loop (quadratic + mod) must trigger 8x batching and match VM.
    let batch_mod = "\
fn work(n: int) -> int
    var acc = 0
    for i in range(n)
        acc = (acc + i * i + (i % 7) * 3) % 1000003
    end
    return acc
end
print(work(0), work(1), work(8), work(9), work(10000))
";
    let emitted = potatolang::backends::c::emit(batch_mod, "modbatch.ptl").unwrap();
    assert!(emitted.code.contains("counter2+=8") || emitted.code.contains("+=8"), "expected 8x batched modulo");
    parity(batch_mod, "mod-batch");

    // Overflowing modular loop must fall back to checked loop and fault identically to VM.
    let mod_ov = "\
fn work(n: int) -> int
    var acc = 0
    for i in range(n)
        acc = (acc + i * 4611686018427387904) % 1000003
    end
    return acc
end
print(work(5))
";
    parity(mod_ov, "mod-overflow");
}

#[test]
fn mandelbrot_lockstep_simd_matches_vm_and_catches_nonfinite() {
    let src = "\
fn work(n: int) -> int
    var checksum = 0
    for y in range(n)
        let ci = 2.0 * y / n - 1.0
        for x in range(n)
            let cr = 2.0 * x / n - 1.5
            var zr = 0.0
            var zi = 0.0
            var k = 0
            while k < 50 and zr * zr + zi * zi <= 4.0
                let next_r = zr * zr - zi * zi + cr
                zi = 2.0 * zr * zi + ci
                zr = next_r
                k += 1
            end
            if k == 50
                checksum += 1
            end
        end
    end
    return checksum
end
print(work(0), work(1), work(3), work(4), work(5), work(37))
";
    let emitted = potatolang::backends::c::emit(src, "mandel.ptl").unwrap();
    assert!(emitted.code.contains("#ifdef __AVX2__"), "expected AVX2 lockstep SIMD");
    parity(src, "mandel-simd");
}

#[test]
fn spectral_norm_avx2_reduction_and_write_elision_match_vm() {
    let src = "\
fn a(i: int, j: int) -> float
    let n = i + j
    return 1.0 / (n * (n + 1) // 2 + i + 1)
end
fn multiply(u: list[float], transpose: bool) -> list[float]
    var v = [0.0] * len(u)
    for i in range(len(u))
        var s = 0.0
        for j in range(len(u))
            if transpose
                s += a(j, i) * u[j]
            else
                s += a(i, j) * u[j]
            end
        end
        v[i] = s
    end
    return v
end
fn work(n: int) -> float
    var u = [1.0] * n
    var v = [0.0] * n
    for k in range(3)
        v = multiply(multiply(u, False), True)
        u = multiply(multiply(v, False), True)
    end
    var uv = 0.0
    var vv = 0.0
    for i in range(n)
        uv += u[i] * v[i]
        vv += v[i] * v[i]
    end
    return math.sqrt(uv / vv)
end
print(f\"{work(17):.9f}\", f\"{work(32):.9f}\")
";
    let emitted = potatolang::backends::c::emit(src, "spec.ptl").unwrap();
    assert!(emitted.code.contains("_mm256_cvtepi32_pd"), "expected AVX2 float reduction");
    parity(src, "spec-simd");
}

#[test]
fn nbody_fissioned_avx2_pair_loop_matches_vm() {
    let src = "\
fn work(steps: int) -> float
    var x = [0.0, 1.0, -1.0, 0.0, 0.0]
    var y = [0.0, 0.0, 0.0, 1.0, -1.0]
    var vx = [0.0, 0.0, 0.0, -0.5, 0.5]
    var vy = [0.0, 0.5, -0.5, 0.0, 0.0]
    for k in range(steps)
        for i in range(5)
            for j in range(i + 1, 5)
                let dx = x[i] - x[j]
                let dy = y[i] - y[j]
                let d2 = dx * dx + dy * dy + 0.01
                let mag = 0.001 / (d2 * math.sqrt(d2))
                vx[i] -= dx * mag
                vx[j] += dx * mag
                vy[i] -= dy * mag
                vy[j] += dy * mag
            end
        end
        for i in range(5)
            x[i] += 0.001 * vx[i]
            y[i] += 0.001 * vy[i]
        end
    end
    var energy = 0.0
    for i in range(5)
        energy += x[i] * x[i] + y[i] * y[i]
    end
    return energy
end
print(f\"{work(500):.9f}\")
";
    let emitted = potatolang::backends::c::emit(src, "nbody.ptl").unwrap();
    assert!(emitted.code.contains("_mm256_sqrt_pd"), "expected AVX2 pair loop");
    parity(src, "nbody-simd");
}

#[test]
fn bake_supports_python_files_directly() {
    let py_loop = "\
a = 0
for i in range(10000):
    a = (a + i * 7) % 1000003
print(a)
";
    parity_ext(py_loop, "py-loop", "py");

    let py_fib = "\
def fib(n):
    return n if n < 2 else fib(n - 1) + fib(n - 2)
print(fib(20))
";
    parity_ext(py_fib, "py-fib", "py");

    let py_bt = "\
def check(t, i):
    if i >= len(t): return 0
    return t[i] + check(t, i * 2 + 1) + check(t, i * 2 + 2)
total = 0
for k in range(8):
    tree = [1] * ((1 << 8) - 1)
    total += check(tree, 0)
print(total)
";
    parity_ext(py_bt, "py-bt", "py");

    let py_nbody = "\
import math
x = [0.0, 1.0, -1.0, 0.0, 0.0]
y = [0.0, 0.0, 0.0, 1.0, -1.0]
vx = [0.0, 0.0, 0.0, -0.5, 0.5]
vy = [0.0, 0.5, -0.5, 0.0, 0.0]
for k in range(200):
    for i in range(5):
        for j in range(i + 1, 5):
            dx = x[i] - x[j]
            dy = y[i] - y[j]
            d2 = dx * dx + dy * dy + 0.01
            mag = 0.001 / (d2 * math.sqrt(d2))
            vx[i] -= dx * mag
            vx[j] += dx * mag
            vy[i] -= dy * mag
            vy[j] += dy * mag
    for i in range(5):
        x[i] += 0.001 * vx[i]
        y[i] += 0.001 * vy[i]
energy = sum(x[i] * x[i] + y[i] * y[i] for i in range(5))
print(f'{energy:.9f}')
";
    parity_ext(py_nbody, "py-nbody", "py");
}
