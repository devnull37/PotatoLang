//! F6: both input generations, semantics at numeric traps, and the 16 shipped examples.
use potatolang::migrate::migrate;

fn migrated(src: &str) -> String {
    let m = migrate(src).unwrap_or_else(|e| panic!("{e}\n{src}"));
    let checked = potatolang::yukon::check_typed_program(&m.source, "migration.ptl");
    assert!(checked.ok(), "{}\n{}", checked.diags.iter().filter(|d| d.is_error()).map(|d| d.one_line()).collect::<Vec<_>>().join("\n"), m.source);
    assert_eq!(potatolang::fmt::format_yukon(&m.source, "migration.ptl").unwrap(), m.source);
    m.source
}

#[test]
fn alpha_numeric_and_syntax_rewrites() {
    let s = migrated("let a = 7 / 2\nlet b = 2 ^ 10\nsay a, b, true, false, nothing\nwrite \"{a}:{b}\"\nrepeat 2\n    say text(a)\nend\nfor i in 1..3\n    say i\nend\n");
    assert!(s.contains("7 // 2"), "{s}");
    assert!(s.contains("2 ** 10"), "{s}");
    assert!(s.contains("end=\"\""), "{s}");
    assert!(s.contains("f\""), "{s}");
    assert!(s.contains("range(1, 3)"), "{s}");
    assert!(s.contains("str(a)"), "{s}");
}

#[test]
fn builtins_mutation_and_keyword_collisions() {
    let s = migrated("let xs = [1, 2]\nxs[0] = 4\nvar ys = []\nys += [3, 4]\nlet pass_ = 9\nfor pass in 0..2\n    say pass\nend\nsay upper(trim(\"abc\")), lower(\"X\"), chars(\"xy\"), starts_with(\"abc\", \"a\"), ends_with(\"abc\", \"c\")\nsay join([\"a\", \"b\"], \",\"), slice(\"abc\", 1), contains(xs, 4), index_of(xs, 99)\nsay reverse(xs), sort(xs), copy(xs), pop(xs), type_of(xs), number(\"2.5\")\n");
    assert!(s.contains("var xs ="), "{s}");
    assert!(s.contains("ys.append([3, 4])"), "{s}");
    assert!(s.contains("for pass__ in"), "{s}");
    assert!(s.contains(".upper()") && s.contains(".strip()"), "{s}");
    assert!(s.contains("sorted(xs)") && s.contains("xs.copy()"), "{s}");
    assert!(s.contains("xs.pop()"), "{s}");
}

#[test]
fn all_sixteen_examples_migrate_and_check() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut examples = std::fs::read_dir(root.join("examples")).unwrap().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "ptl")).collect::<Vec<_>>();
    examples.sort();
    assert_eq!(examples.len(), 16);
    for path in examples {
        let old = std::fs::read_to_string(&path).unwrap();
        let m = migrate(&old).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        let checked = potatolang::yukon::check_program(&m.source, "migration.ptl");
        assert!(checked.ok(), "{}:\n{}\n{}", path.display(), checked.diags.iter().filter(|d| d.is_error()).map(|d| d.one_line()).collect::<Vec<_>>().join("\n"), m.source);
        assert_eq!(potatolang::fmt::format_yukon(&m.source, "migration.ptl").unwrap(), m.source);
    }
}

#[test]
fn strings_comments_and_user_functions_are_not_blindly_renamed() {
    let s = migrated("# say ret text ^ random\nfn shout(x)\n    ret x + 1\nend\nlet x = \"ret say text\" # ret upper(x)\nsay shout(2), x, \"\\{literal\\} {shout(4)}\"\n");
    assert!(s.contains("# say ret text ^ random"));
    assert!(s.contains("fn shout(x)"));
    assert!(s.contains("shout(2)"));
    assert!(s.contains("\"ret say text\" # ret upper(x)"));
    assert!(s.contains("{{literal}}"));
}

#[test]
fn helpers_and_repeat_targets_do_not_collide() {
    let s = migrated("let ptl_migrate_int_div = 5\nrepeat 1\n    say -7 / 2\nend\nrepeat 1\n    say ptl_migrate_int_div\nend\n");
    assert!(s.contains("fn ptl_migrate__int_div("));
}

#[test]
fn annotations_keep_types_and_their_scope() {
    let s = migrated("fn half(x: int) -> int\n    ret x / 2\nend\nfn label(x: text) -> text\n    ret upper(x)\nend\nlet text_value: text = \"spud\"\nlet truth_value: truth = true\nsay half(7), label(text_value), truth_value\n");
    assert!(s.contains("fn half(x: int) -> int"), "{s}");
    assert!(s.contains("fn label(x: str) -> str"), "{s}");
    assert!(s.contains("text_value: str"), "{s}");
    assert!(s.contains("truth_value: bool"), "{s}");
}

#[test]
fn malformed_input_is_rejected() {
    assert!(migrate("let x = (\n").is_err());
    assert!(migrate("say \"{missing\"\n").is_err());
}

fn run_yukon(src: &str, input: &str) -> String {
    let mut it = potatolang::interp::yukon::Interpreter::new(
        ptl_rt::builtins::host::MemoryHost::new(input),
        potatolang::interp::yukon::Options { seed: 42, ..Default::default() },
    );
    assert_eq!(it.run(src, "migration.ptl").unwrap_or_else(|e| panic!("{}\n{src}", e.one_line())), 0);
    it.runtime.host.output
}

#[test]
fn signed_numerics_and_old_builtin_behavior_match_reference() {
    let old = r#"var xs = [1, 2]
let i = pop(xs)
say -7 / 2, 7 / -2, -7 % 3, 7 % -3, -2 ^ 2, 2 ^ -2
say round(2.5), round(-2.5), round(1.49), index_of(xs, 99)
say join([true, nothing, 2], ","), type_of(1), type_of("a"), type_of(false)
say xs, i
"#;
    let expected = potatolang::run_to_string_tree(old, "", 42);
    assert_eq!(expected.1, 0, "{}", expected.0);
    let new = migrated(old);
    assert_eq!(run_yukon(&new, ""), expected.0, "{new}");
}

#[test]
fn retrying_numeric_input_and_trimmed_text_are_preserved() {
    let old = r#"let name = ask("Name: ")
let n = ask_num("Number: ")
say name, n, n / 2
"#;
    let input = "  Spud  \nbad\n7\n";
    let expected = potatolang::run_to_string_tree(old, input, 42);
    assert_eq!(expected.1, 0);
    assert_eq!(run_yukon(&migrated(old), input), expected.0);
}

#[test]
fn deterministic_example_goldens_are_preserved_under_r3() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let names = ["hello", "99_potatoes", "fibonacci", "fizzmash", "legacy_math", "potato_cipher", "sack_sort", "tour"];
    for name in names {
        let path = root.join("examples").join(format!("{name}.ptl"));
        let old = std::fs::read_to_string(&path).unwrap();
        let golden = std::fs::read_to_string(path.with_extension("out")).unwrap();
        let new = migrated(&old);
        assert_eq!(run_yukon(&new, ""), golden, "{name}\n{new}");
    }
}

#[test]
fn empty_separator_punctuation_and_float_repr_are_preserved() {
    let old = "say split(\"ab\", \"\"), peel(\" [Spud!] \")\nsay 0.00001, -0.00001, text(0.00001), int(\"2.5\")\nsay -1.0 % 100000000000000000000.0, -0.0 % 3.0\n";
    let expected = potatolang::run_to_string_tree(old, "", 42);
    assert_eq!(expected.1, 0);
    let new = migrated(old);
    assert_eq!(run_yukon(&new, ""), expected.0, "{new}");
}

#[test]
fn cli_stdout_and_output_file_are_yukon_and_input_is_unchanged() {
    let temp = std::env::temp_dir().join(format!("ptl-f6-cli-{}", std::process::id()));
    std::fs::create_dir_all(&temp).unwrap();
    let input = temp.join("old.ptl");
    let output = temp.join("new.ptl");
    let old = "say 7 / 2\n";
    std::fs::write(&input, old).unwrap();
    let status = std::process::Command::new(env!("CARGO_BIN_EXE_potato")).arg("migrate").arg(&input).arg("-o").arg(&output).output().unwrap();
    assert!(status.status.success(), "{}", String::from_utf8_lossy(&status.stderr));
    assert_eq!(std::fs::read_to_string(&output).unwrap(), "print(7 // 2)\n");
    let stdout = std::process::Command::new(env!("CARGO_BIN_EXE_potato")).arg("migrate").arg(&input).output().unwrap();
    assert!(stdout.status.success());
    assert_eq!(stdout.stdout, b"print(7 // 2)\n");
    assert_eq!(std::fs::read_to_string(&input).unwrap(), old);
    std::fs::write(&input, "say (\n").unwrap();
    let bad = std::process::Command::new(env!("CARGO_BIN_EXE_potato")).arg("migrate").arg(&input).arg("-o").arg(&output).output().unwrap();
    assert_eq!(bad.status.code(), Some(1));
    assert_eq!(std::fs::read_to_string(&output).unwrap(), "print(7 // 2)\n");
    std::fs::remove_dir_all(&temp).unwrap();
}

#[test]
fn rng_examples_execute_deterministically_with_documented_stream_change() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let names = ["countdown", "growing_potato", "guess_the_potato", "hang_spud", "potato_farm", "potato_mad_libs", "potato_quiz", "rock_paper_potato"];
    for name in names {
        let path = root.join("examples").join(format!("{name}.ptl"));
        let old = std::fs::read_to_string(&path).unwrap();
        let result = migrate(&old).unwrap();
        assert!(result.notes.iter().any(|(_, n)| n.starts_with("Yukon uses")), "missing RNG migration note: {name}");
        let mut input = std::fs::read_to_string(path.with_extension("in")).unwrap_or_default();
        // The new RNG can require more rounds than the old fixtures. Supply bounded extra
        // input; exact old stdout is tested separately on all eight deterministic examples.
        if name == "guess_the_potato" { input.push_str("50\n50\n50\n"); }
        if name == "rock_paper_potato" { input.push_str(&"rock\n".repeat(30)); }
        if name == "hang_spud" { input.push_str("q\nx\nz\nv\nj\nb\n"); }
        let first = run_yukon(&result.source, &input);
        assert_eq!(first, run_yukon(&result.source, &input), "{name} is nondeterministic");
        assert!(!first.is_empty());
    }
}

#[test]
fn numeric_parameters_from_mixed_call_sites_keep_dynamic_division() {
    let old = "fn half(x)\n    ret x / 2\nend\nsay half(7), half(7.0), half(-7), half(-7.0)\nsay (2 ^ -2) / 3\n";
    let expected = potatolang::run_to_string_tree(old, "", 42);
    assert_eq!(expected.1, 0);
    assert_eq!(run_yukon(&migrated(old), ""), expected.0);
}

#[test]
fn nested_list_append_and_global_mutation_keep_their_behavior() {
    let old = "let xs = [[1]]\nfn change()\n    xs[0] += 2\nend\nchange()\nsay xs\n";
    let expected = potatolang::run_to_string_tree(old, "", 42);
    assert_eq!(expected.1, 0);
    let new = migrated(old);
    assert!(new.contains("var xs ="), "{new}");
    assert_eq!(run_yukon(&new, ""), expected.0);
}

#[test]
fn caller_visible_alias_mutations_are_flagged_for_review() {
    let old = "var a = [1]\nlet b = a\na += 2\nfn change(xs)\n    xs += 3\nend\nchange(a)\nsay a, b\n";
    let m = migrate(old).unwrap();
    assert!(m.notes.iter().any(|(_, n)| n.contains("no longer creates a shared list")));
    assert!(m.notes.iter().any(|(_, n)| n.contains("local value copy")));
    assert!(m.source.contains("fn change(var xs)"));
    assert!(potatolang::yukon::check_program(&m.source, "migration.ptl").ok());
}
