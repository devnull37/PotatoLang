//! The Pantry: every built-in function, with its arity and a one-line description.

pub struct Builtin {
    pub name: &'static str,
    pub min: usize,
    /// `usize::MAX` means "any number".
    pub max: usize,
    pub doc: &'static str,
}

const ANY: usize = usize::MAX;

pub static BUILTINS: &[Builtin] = &[
    // Text shelf
    Builtin { name: "len", min: 1, max: 1, doc: "len(x): how many items in a list or characters in text" },
    Builtin { name: "upper", min: 1, max: 1, doc: "upper(t): TEXT IN CAPITALS" },
    Builtin { name: "lower", min: 1, max: 1, doc: "lower(t): text in lowercase" },
    Builtin { name: "trim", min: 1, max: 1, doc: "trim(t): remove spaces from both ends" },
    Builtin { name: "split", min: 1, max: 2, doc: "split(t, sep): cut text into a list (by spaces if no sep)" },
    Builtin { name: "join", min: 1, max: 2, doc: "join(xs, sep): glue a list into text" },
    Builtin { name: "contains", min: 2, max: 2, doc: "contains(x, v): is v in the list or text?" },
    Builtin { name: "replace", min: 3, max: 3, doc: "replace(t, old, new): swap every old for new" },
    Builtin { name: "starts_with", min: 2, max: 2, doc: "starts_with(t, p): does t start with p?" },
    Builtin { name: "ends_with", min: 2, max: 2, doc: "ends_with(t, p): does t end with p?" },
    Builtin { name: "chars", min: 1, max: 1, doc: "chars(t): a list of the characters in t" },
    Builtin { name: "index_of", min: 2, max: 2, doc: "index_of(x, v): position of v in a list or text, or -1" },
    Builtin { name: "slice", min: 2, max: 3, doc: "slice(x, from, to): part of a list or text (to is not included)" },
    // Number shelf
    Builtin { name: "number", min: 1, max: 1, doc: "number(x): turn text into an int or float" },
    Builtin { name: "int", min: 1, max: 1, doc: "int(x): a whole number (cuts off decimals)" },
    Builtin { name: "float", min: 1, max: 1, doc: "float(x): a decimal number" },
    Builtin { name: "text", min: 1, max: 1, doc: "text(x): turn anything into text" },
    Builtin { name: "round", min: 1, max: 1, doc: "round(x): nearest whole number" },
    Builtin { name: "floor", min: 1, max: 1, doc: "floor(x): round down" },
    Builtin { name: "ceil", min: 1, max: 1, doc: "ceil(x): round up" },
    Builtin { name: "abs", min: 1, max: 1, doc: "abs(x): drop the minus sign" },
    Builtin { name: "sqrt", min: 1, max: 1, doc: "sqrt(x): square root" },
    Builtin { name: "min", min: 1, max: ANY, doc: "min(a, b, ...): the smallest (also works on one list)" },
    Builtin { name: "max", min: 1, max: ANY, doc: "max(a, b, ...): the biggest (also works on one list)" },
    Builtin { name: "random", min: 0, max: 2, doc: "random(a, b): a whole number from a to b. random(): a float from 0 to 1" },
    Builtin { name: "time", min: 0, max: 0, doc: "time(): milliseconds since 1970" },
    // Input shelf
    Builtin { name: "ask", min: 0, max: 1, doc: "ask(prompt): print the prompt, read one line of input as text (trimmed)" },
    Builtin { name: "ask_num", min: 0, max: 1, doc: "ask_num(prompt): like ask, but keeps asking until it gets a number" },
    // List shelf
    Builtin { name: "range", min: 2, max: 3, doc: "range(a, b, step): the list a, a+step, ... up to b, not including b (step defaults to 1)" },
    Builtin { name: "sort", min: 1, max: 1, doc: "sort(xs): a sorted copy of the list" },
    Builtin { name: "reverse", min: 1, max: 1, doc: "reverse(x): a backwards copy of a list or text" },
    Builtin { name: "copy", min: 1, max: 1, doc: "copy(xs): a separate copy of a list" },
    Builtin { name: "pop", min: 1, max: 1, doc: "pop(xs): remove the last item and give it back" },
    Builtin { name: "pick", min: 1, max: 1, doc: "pick(xs): a random item" },
    Builtin { name: "shuffle", min: 1, max: 1, doc: "shuffle(xs): a shuffled copy of the list" },
    Builtin { name: "sum", min: 1, max: 1, doc: "sum(xs): add up a list of numbers" },
    Builtin { name: "type_of", min: 1, max: 1, doc: "type_of(x): \"int\", \"float\", \"text\", \"truth\", \"list\" or \"nothing\"" },
    // The spud shelf
    Builtin { name: "potato", min: 0, max: 0, doc: "potato(): a random potato variety" },
    Builtin { name: "potato_fact", min: 0, max: 0, doc: "potato_fact(): a true fact about potatoes" },
    Builtin { name: "mash", min: 1, max: 1, doc: "mash(xs): squish a list into one text" },
    Builtin { name: "peel", min: 1, max: 1, doc: "peel(t): strip spaces and punctuation from both ends" },
    Builtin { name: "spud", min: 0, max: 0, doc: "spud(): 🥔" },
];

pub fn find(name: &str) -> Option<&'static Builtin> {
    BUILTINS.iter().find(|b| b.name == name)
}

pub fn arity_text(min: usize, max: usize) -> String {
    let things = |n: usize| if n == 1 { "1 thing".to_string() } else { format!("{} things", n) };
    if min == max {
        things(min)
    } else if max == ANY {
        format!("at least {}", things(min))
    } else {
        format!("{} to {}", min, things(max))
    }
}
