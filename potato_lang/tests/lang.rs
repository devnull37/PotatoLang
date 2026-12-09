//! Focused tests for PotatoLang 2.0 "Yukon": semantics, the name checker, diagnostics (codes,
//! spans and fixes), fmt, migrate, the test runner and the spec.

use potatolang::fmt::format_source;
use potatolang::migrate::migrate;
use potatolang::parser::parse_program;
use potatolang::{run_to_string, PotatoError};

fn run(src: &str) -> String {
    run_with(src, "")
}

fn run_with(src: &str, stdin: &str) -> String {
    let (out, code) = run_to_string(src, stdin, 42);
    assert_eq!(code, 0, "program failed:\n{}", out);
    out
}

/// Run a program that should fail; returns (output including the rendered error, exit code).
fn fail(src: &str) -> (String, i32) {
    let (out, code) = run_to_string(src, "", 42);
    assert_ne!(code, 0, "expected a problem, but it ran fine:\n{}", out);
    (out, code)
}

/// The syntax/check problem of a program that must not parse.
fn check_err(src: &str) -> PotatoError {
    match parse_program(src) {
        Ok(_) => panic!("expected a problem in:\n{}", src),
        Err(e) => e,
    }
}

/// Apply an error's fix to the source.
fn apply_fix(src: &str, e: &PotatoError) -> String {
    let f = e.fix.as_ref().expect("the problem has no fix");
    let mut lines: Vec<String> = src.lines().map(|s| s.to_string()).collect();
    while lines.len() < f.line {
        lines.push(String::new());
    }
    let chars: Vec<char> = lines[f.line - 1].chars().collect();
    let a = (f.col - 1).min(chars.len());
    let b = (a + f.len).min(chars.len());
    let new: String = chars[..a].iter().collect::<String>() + &f.replacement + &chars[b..].iter().collect::<String>();
    lines[f.line - 1] = new;
    lines.join("\n")
}

// ---------------------------------------------------------------- the basics

#[test]
fn hello_template_runs() {
    assert_eq!(run("say \"Hello, World\"\nsleep(1000)\nsay \"After 1 second\""), "Hello, World\nAfter 1 second\n");
}

#[test]
fn main_ptl_still_prints_15_5_50_2_0() {
    assert_eq!(run(include_str!("../main.ptl")), "15\n5\n50\n2\n0\n");
}

#[test]
fn mod_is_a_fine_variable_name() {
    assert_eq!(run("let mod = 7 % 4\nsay mod"), "3\n");
}

#[test]
fn comments_blank_lines_and_trailing_comments() {
    assert_eq!(run("# a comment\n\nlet x = 1 # trailing\nsay x # also here\n    # indented"), "1\n");
}

// ---------------------------------------------------------------- values and operators

#[test]
fn arithmetic_rules() {
    assert_eq!(run("say 7 / 2, 7.0 / 2, -7 / 2, -7 % 3, 2 ^ 10, -2 ^ 2, 1 + 2.5"), "3 3.5 -3 -1 1024 -4 3.5\n");
}

#[test]
fn text_joins_with_anything() {
    assert_eq!(run("say \"Score: \" + 5, 1.5 + \"!\", \"ha\" * 3, [1] + [2]"), "Score: 5 1.5! hahaha [1, 2]\n");
}

#[test]
fn interpolation_and_escapes() {
    assert_eq!(run("let name = \"Spud\"\nsay \"Hi {name}, next year {1 + 1}! \\{x\\} \\\"q\\\" a\\\\b\""), "Hi Spud, next year 2! {x} \"q\" a\\b\n");
}

#[test]
fn strings_inside_interpolation() {
    assert_eq!(run("let g = [\"a\", \"b\"]\nsay \"x {join(g, \", \")} y {len(\"spud\")}\""), "x a, b y 4\n");
}

#[test]
fn floats_print_with_a_point() {
    assert_eq!(run("say 2.0, 0.1 + 0.2, 10.0 ^ 20, 1.0 / 100000"), "2.0 0.30000000000000004 1e+20 1e-5\n");
}

#[test]
fn equality_and_comparison() {
    assert_eq!(run("say 2 == 2.0, \"a\" == \"a\", 1 != 2, [1, [2]] == [1, [2]], 1 == \"1\", \"b\" > \"a\", 2 in [1, 2], \"z\" not in \"spud\""), "true true true true false true true true\n");
}

#[test]
fn logic_is_words() {
    assert_eq!(run("say true and not false, false or true, not (1 > 2)"), "true true true\n");
}

#[test]
fn lists_are_shared_until_copied() {
    assert_eq!(run("let a = [1]\nlet b = a\nlet c = copy(a)\nb[0] = 5\nsay a, c"), "[5] [1]\n");
}

#[test]
fn negative_indexes_and_nested_assignment() {
    assert_eq!(run("let g = [[1, 2], [3, 4]]\ng[-1][0] = 9\ng[0][1] = 7\nsay g, g[1][-1], \"spud\"[-1]"), "[[1, 7], [9, 4]] 4 d\n");
}

#[test]
fn plus_equals_is_smart() {
    assert_eq!(run("var n = 1\nvar t = \"a\"\nvar l = []\nn += 2\nt += \"b\"\nl += 3\nn -= 1\nn *= 10\nsay n, t, l"), "20 ab [3]\n");
}

#[test]
fn remove_takes_the_first_match() {
    assert_eq!(run("let sack = [1, 2, 1]\nremove(sack, 1)\nsay sack"), "[2, 1]\n");
}

#[test]
fn random_is_repeatable_with_a_seed() {
    let a = run("say random(1, 1000), random(1, 1000), pick([1, 2, 3])");
    let b = run("say random(1, 1000), random(1, 1000), pick([1, 2, 3])");
    assert_eq!(a, b);
}

// ---------------------------------------------------------------- control flow

#[test]
fn elif_chains() {
    let src = "fn size(n)\n    if n < 10\n        ret \"small\"\n    elif n < 100\n        ret \"medium\"\n    else\n        ret \"large\"\n    end\nend\nsay size(1), size(50), size(500)";
    assert_eq!(run(src), "small medium large\n");
}

#[test]
fn ranges_leave_out_the_end() {
    assert_eq!(run("for i in 0..3\n    write i\nend\nsay \"\"\nfor i in 3..0\n    write i\nend\nsay \"|\""), "012\n|\n");
}

#[test]
fn for_each_repeat_break_continue() {
    let src = "for c in \"abc\"\n    if c == \"b\"\n        continue\n    end\n    write c\nend\nsay \"\"\nwhile true\n    break\nend\nrepeat 0\n    say \"never\"\nend\nrepeat 2\n    write \"x\"\nend\nfor x in [1, 2]\n    write x\nend\nsay \"\"";
    assert_eq!(run(src), "ac\nxx12\n");
}

#[test]
fn range_builtin_matches_for_loops() {
    assert_eq!(run("say range(0, 3), range(3, 0), range(10, 0, -3), range(1, 10, 4)"), "[0, 1, 2] [] [10, 7, 4, 1] [1, 5, 9]\n");
    assert!(fail("say range(1, 2, 0)").0.contains("step can't be 0"));
}

#[test]
fn functions_are_hoisted_and_recursive() {
    assert_eq!(run("say fact(10)\nfn fact(n)\n    if n <= 1\n        ret 1\n    end\n    ret n * fact(n - 1)\nend"), "3628800\n");
}

#[test]
fn functions_read_and_change_global_vars() {
    let src = "var score = 0\nfn win()\n    score += 10\n    let local = 1\nend\nwin()\nwin()\nsay score";
    assert_eq!(run(src), "20\n");
}

#[test]
fn parameters_can_change() {
    assert_eq!(run("fn down(n)\n    while n > 0\n        n -= 1\n    end\n    ret n\nend\nsay down(5)"), "0\n");
}

#[test]
fn ask_and_ask_num() {
    let out = run_with("let name = ask(\"Name? \")\nlet age = ask_num(\"Age? \")\nsay name, age + 1", "  Spud \ntwelve\n12\n");
    assert_eq!(out, "Name? Age? 🥔 That's not a number. Try again!\nAge? Spud 13\n");
    assert_eq!(run_with("say int(ask()) * 2", "21\n"), "42\n");
}

#[test]
fn exit_codes_pass_through() {
    let (out, code) = run_to_string("say 1\nexit(7)\nsay 2", "", 1);
    assert_eq!((out.as_str(), code), ("1\n", 7));
    let (_, code) = run_to_string("fn f()\n    exit(4)\nend\nsay f()", "", 1);
    assert_eq!(code, 4);
}

#[test]
fn draw_potato_draws_spud() {
    assert!(run("draw potato").contains("(o o)"));
}

#[test]
fn assert_passes_and_fails() {
    assert_eq!(run("assert 1 + 1 == 2\nsay \"ok\""), "ok\n");
    let (out, code) = fail("let x = 3\nassert x * 2 == 7");
    assert_eq!(code, 1);
    assert!(out.contains("This assert failed: x * 2 == 7"), "{}", out);
}

// ---------------------------------------------------------------- builtins

#[test]
fn text_builtins() {
    assert_eq!(
        run("say split(\"a b  c\"), join([1, 2], \"-\"), replace(\"aXa\", \"X\", \"-\"), index_of(\"potato\", \"ta\"), slice(\"potato\", 2, 4), peel(\"  ..hey!  \"), chars(\"ab\"), mash([\"a\", 1])"),
        "[\"a\", \"b\", \"c\"] 1-2 a-a 2 ta hey [\"a\", \"b\"] a1\n"
    );
}

#[test]
fn number_builtins() {
    assert_eq!(run("say round(2.5), round(-2.5), floor(1.9), ceil(1.1), abs(-3), sqrt(9), min(3, 1), max([1, 9]), int(\"7\"), number(\"2.5\"), sum([1, 2, 3])"), "3 -3 1 2 3 3.0 1 9 7 2.5 6\n");
}

#[test]
fn list_builtins() {
    assert_eq!(run("let l = [3, 1, 2]\nsay sort(l), reverse(l), pop(l), l, type_of(l), len(shuffle(l))"), "[1, 2, 3] [2, 1, 3] 2 [3, 1] list 2\n");
}

// ---------------------------------------------------------------- let, var and the name checker

#[test]
fn assigning_to_let_is_an_error_with_a_fix() {
    let src = "let x = 1\nx = 2";
    let e = check_err(src);
    assert_eq!(e.code, "E107");
    assert_eq!((e.line, e.col, e.len), (2, 1, 1));
    assert_eq!(apply_fix(src, &e), "var x = 1\nx = 2");
    assert!(parse_program(&apply_fix(src, &e)).is_ok());
    assert_eq!(check_err("let n = 1\nn += 1").code, "E107");
    assert_eq!(check_err("let n = 1\nfn f()\n    n = 2\nend").code, "E107");
}

#[test]
fn let_lists_can_still_change_inside() {
    assert_eq!(run("let xs = [1, 2]\nxs[0] = 9\nremove(xs, 2)\nsay xs"), "[9]\n");
}

#[test]
fn names_are_made_once_per_scope() {
    let e = check_err("var x = 1\nvar x = 2");
    assert_eq!(e.code, "E108");
    assert_eq!(apply_fix("var x = 1\nvar x = 2", &e), "var x = 1\nx = 2");
    // Each function has its own names.
    assert_eq!(run("let x = 1\nfn f()\n    let x = 2\n    ret x\nend\nsay x, f()"), "1 2\n");
    // A let in a loop body is one name, made again each time round.
    assert_eq!(run("for i in 0..3\n    let sq = i * i\n    write sq\nend\nsay \"\""), "014\n");
}

#[test]
fn changing_an_unknown_variable_is_an_error() {
    let src = "count = 1";
    let e = check_err(src);
    assert_eq!(e.code, "E109");
    assert_eq!(apply_fix(src, &e), "var count = 1");
    let e = check_err("var total = 0\ntotl += 1");
    assert_eq!(e.fix.as_ref().unwrap().replacement, "total");
}

#[test]
fn loop_variables_cant_change() {
    assert_eq!(check_err("for i in 0..3\n    i = 5\nend").code, "E120");
}

#[test]
fn keywords_are_not_names() {
    assert_eq!(check_err("let end = 1").code, "E114");
    assert_eq!(check_err("fn len(x)\nend").code, "E118");
}

// ---------------------------------------------------------------- diagnostics

#[test]
fn old_syntax_gets_a_fix() {
    let cases = [
        ("new var x = 5", "var x = 5"),
        ("print to terminal \"hi\"", "say \"hi\""),
        ("print \"hi\"", "say \"hi\""),
        ("func f()\nend", "fn f()\nend"),
        ("fn f()\n    return 1\nend", "fn f()\n    ret 1\nend"),
        ("if true\n    say 1\notherwise\n    say 2\nend", "if true\n    say 1\nelse\n    say 2\nend"),
        ("if true\n    say 1\nelse if false\n    say 2\nend", "if true\n    say 1\nelif false\n    say 2\nend"),
        ("say 2 ** 3", "say 2 ^ 3"),
        ("say true && false", "say true and false"),
        ("say 1 is 1", "say 1 == 1"),
        ("say True", "say true"),
        ("if 1 == 1:\n    say 1\nend", "if 1 == 1\n    say 1\nend"),
        ("say 'hi'", "say \"hi\""),
        ("repeat 3 times\nend", "repeat 3\nend"),
        ("say length([1])", "say len([1])"),
        ("let x = 1\nif x = 1\nend", "let x = 1\nif x == 1\nend"),
        ("exit", "exit()"),
    ];
    for (src, want) in cases {
        let e = check_err(src);
        let fixed = apply_fix(src, &e);
        assert_eq!(fixed, want, "fixing {:?} ({})", src, e.message);
        assert!(parse_program(&fixed).is_ok(), "the fix for {:?} still fails", src);
    }
}

#[test]
fn codes_are_stable() {
    assert_eq!(check_err("if true\nsay 1").code, "E103");
    assert_eq!(check_err("end").code, "E104");
    assert_eq!(check_err("say nope(1)").code, "E105");
    assert_eq!(check_err("say upper(1, 2)").code, "E106");
    assert_eq!(check_err("break").code, "E110");
    assert_eq!(check_err("ret 1").code, "E111");
    assert_eq!(check_err("1 + 2").code, "E113");
    assert_eq!(check_err("say \"open").code, "E102");
    assert_eq!(check_err("say 1 < 2 < 3").code, "E117");
    assert_eq!(check_err("if true\n    test \"x\"\n    end\nend").code, "E119");
    assert_eq!(check_err("let x = sleep(1)").code, "E121");
}

#[test]
fn runtime_codes() {
    let code = |src: &str| -> String {
        let prog = parse_program(src).unwrap();
        let mut io = potatolang::BufferIo::new("");
        let mut it = potatolang::Interp::new(&mut io, Some(1));
        it.run(&prog).unwrap_err().code.to_string()
    };
    assert_eq!(code("say 1 / 0"), "R201");
    assert_eq!(code("say 9223372036854775807 + 1"), "R202");
    assert_eq!(code("say nope"), "R203");
    assert_eq!(code("say [1][5]"), "R205");
    assert_eq!(code("say 1 + true"), "R206");
    assert_eq!(code("if 5\nend"), "R207");
    assert_eq!(code("assert false"), "R209");
    assert_eq!(code("say ask()"), "R210");
}

#[test]
fn json_diagnostics_have_the_agreed_shape() {
    let src = "let x = 1\nx = 2";
    let j = check_err(src).to_json("a.ptl", src);
    assert_eq!(
        j,
        "{\"code\":\"E107\",\"severity\":\"error\",\"file\":\"a.ptl\",\"span\":{\"line\":2,\"col\":1,\"len\":1},\"message\":\"'x' was made with 'let' (line 1), so it can't change.\",\"hint\":\"If it should change, make it with 'var' on line 1.\",\"fix\":{\"span\":{\"line\":1,\"col\":1,\"len\":3},\"replacement\":\"var\"}}"
    );
    let j = check_err("say \"a\\\"b\" +").to_json("q.ptl", "say \"a\\\"b\" +");
    assert!(j.contains("\"fix\":null") && j.contains("\"code\":\"E101\""), "{}", j);
}

#[test]
fn unknown_statement_suggests_a_fix() {
    let (out, code) = fail("sai \"hi\"");
    assert_eq!(code, 2);
    assert!(out.contains("I don't know a statement called 'sai'") && out.contains("Did you mean 'say'?"), "{}", out);
}

#[test]
fn unknown_variable_suggests_a_fix() {
    let (out, code) = fail("let harvest = 1\nsay harvets");
    assert_eq!(code, 1);
    assert!(out.contains("line 2 (while running)") && out.contains("Did you mean 'harvest'?"), "{}", out);
}

#[test]
fn caret_points_at_the_problem() {
    let (out, _) = fail("let x = 1 / 0");
    assert!(out.contains(" 1 | let x = 1 / 0\n   |         ^^^^^ You divided by zero."), "{}", out);
}

#[test]
fn unclosed_blocks_and_stray_closers() {
    assert!(fail("if true\nsay 1").0.contains("never gets its 'end'"));
    assert!(fail("end").0.contains("no block is open"));
    assert!(fail("while true\nelse\nend").0.contains("'else' needs an 'if'"));
}

#[test]
fn wrong_number_of_arguments() {
    assert!(fail("fn f(a, b)\nend\nf(1)").0.contains("'f' wants 2 things but you gave it 1"));
    assert!(fail("say upper(1, 2)").0.contains("'upper' wants 1 thing but you gave it 2"));
}

#[test]
fn conditions_must_be_truths() {
    assert!(fail("if 5\nend").0.contains("needs to be true or false"));
}

#[test]
fn bare_words_need_quotes() {
    assert!(fail("say hello world").0.contains("aren't in quotes"));
}

#[test]
fn runaway_recursion_is_caught() {
    let (out, code) = fail("fn dig(n)\n    ret dig(n + 1)\nend\nsay dig(1)");
    assert_eq!(code, 1);
    assert!(out.contains("calls deep"), "{}", out);
}

#[test]
fn int_overflow_is_an_error() {
    assert!(fail("say 9223372036854775807 + 1").0.contains("too big"));
}

#[test]
fn running_out_of_input() {
    assert!(fail("let x = ask(\"? \")").0.contains("there is no more"));
}

#[test]
fn multi_line_lists_get_a_helpful_hint() {
    assert!(fail("let q = [\n1]").0.contains("fit on one line"));
}

// ---------------------------------------------------------------- fmt

#[test]
fn fmt_makes_the_canonical_form() {
    let messy = "fn f( n )\nif n>1   # big?\nsay \"big\" ,n\n  else\n        say -n*2,xs[ 0 ],  f(n-1)\nend\nend\n\n\n\nfor i in 0 .. 3\nsay [1,2 ,3][i]\nend\n";
    let tidy = "fn f(n)\n    if n > 1 # big?\n        say \"big\", n\n    else\n        say -n * 2, xs[0], f(n - 1)\n    end\nend\n\nfor i in 0..3\n    say [1, 2, 3][i]\nend\n";
    assert_eq!(format_source(messy).unwrap(), tidy);
    assert_eq!(format_source(tidy).unwrap(), tidy);
}

#[test]
fn fmt_refuses_broken_programs() {
    assert!(format_source("if true\nsay 1").is_err());
}

// ---------------------------------------------------------------- migrate

fn run_migrated(src: &str, input: &str) -> String {
    let mut it = potatolang::interp::yukon::Interpreter::new(
        ptl_rt::builtins::host::MemoryHost::new(input),
        potatolang::interp::yukon::Options { seed: 42, ..Default::default() },
    );
    assert_eq!(it.run(src, "migration.ptl").unwrap_or_else(|e| panic!("{}\n{src}", e.one_line())), 0);
    it.runtime.host.output
}

#[test]
fn migrate_rewrites_1_0_programs() {
    let old = "new var n = 0\nloop do\nn = n + 1\nif n == 3\nquit_loop\n}\nquit_loop\nprint to terminal n";
    let m = migrate(old).unwrap();
    // The last quit_loop closed the 1.0 `loop do`; the inner one leaves the loop.
    assert_eq!(m.source, "var n = 0\nwhile True\n    n = n + 1\n    if n == 3\n        break\n    end\nend\nprint(n)\n");
    assert_eq!(run_migrated(&m.source, ""), "3\n");
}

#[test]
fn migrate_keeps_comments_and_meaning() {
    let old = "// the 2024 classic\nnew var a = 10   # ten\nbtw five\nnew var b = 5\nfunc greet who,times\nrepeat times times\nyell \"hi \" + who\nend\nendfunc\ncall greet with \"spud\", 2\ncount i from 3 to 1\nwrite i\nend\ncount i from 1 to 10 by 4\nwrite i\nend\nsay \"\"\nin con name str\nask \"Age? \" into age as number\nsay name, age + a + b, length of \"abc\", random from 1 to 1";
    let m = migrate(old).unwrap();
    assert!(m.source.contains("# the 2024 classic\nlet a = 10 # ten\n# five\n"), "{}", m.source);
    assert!(m.source.contains("fn greet(who, times)"), "{}", m.source);
    let old_out = "HI SPUD\nHI SPUD\n321159\nEnter input: \nAge? Spud 16 3 1\n";
    assert_eq!(run_migrated(&m.source, "Spud\n1\n"), old_out);
}

#[test]
fn migrate_hoists_names_made_in_two_branches() {
    let old = "if yes\nnew var msg = \"a\"\notherwise\nnew var msg = \"b\"\nend\nsay msg";
    let m = migrate(old).unwrap();
    assert_eq!(m.source, "var msg = None\nif True\n    msg = \"a\"\nelse\n    msg = \"b\"\nend\nprint(msg)\n");
}

#[test]
fn migrated_examples_are_fmt_clean() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("examples");
    for e in std::fs::read_dir(dir).unwrap().flatten() {
        let p = e.path();
        if p.extension().map(|x| x == "ptl").unwrap_or(false) {
            let src = std::fs::read_to_string(&p).unwrap();
            assert_eq!(format_source(&src).unwrap(), src, "{} is not in canonical form", p.display());
        }
    }
}

// ---------------------------------------------------------------- tests and spec

#[test]
fn test_blocks_run_only_under_potato_test() {
    let src = "fn double(x)\n    ret x * 2\nend\nlet base = 10\nsay \"top\"\ntest \"double works\"\n    assert double(base) == 20\nend\ntest \"this one fails\"\n    say \"inside\"\n    assert double(2) == 5\nend\ntest \"names stay inside\"\n    let base = 1\n    assert base == 1\nend";
    assert_eq!(run(src), "top\n");
    let prog = parse_program(src).unwrap();
    let r = potatolang::testing::run_tests(&prog, "", 42);
    assert_eq!(r.setup_output, "top\n");
    assert_eq!((r.passed(), r.failed()), (2, 1));
    assert_eq!(r.results[1].output, "inside\n");
    assert_eq!(r.results[1].error.as_ref().unwrap().code, "R209");
}

#[test]
fn spec_is_short() {
    let words = potatolang::SPEC.split_whitespace().count();
    let chars = potatolang::SPEC.chars().count();
    // About 4 characters per token for this kind of text; stay well under 2,500 tokens.
    assert!(chars / 4 < 2500 && words < 1800, "the spec is {} characters, {} words", chars, words);
    assert!(potatolang::SPEC.contains("Yukon"));
}
