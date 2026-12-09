//! The bytecode: register instructions, 12 bytes each.
//!
//! Every instruction names its operands as registers of the current frame (`Reg`). In a
//! function, registers 0.. hold the parameters, then the other locals, then temporaries. In the
//! top level, register N *is* global slot N (the globals live at the bottom of the register
//! stack), so top-level code reads and writes globals with no extra instruction. Functions
//! reach globals with `GetGlobal` / `SetGlobal`.
//!
//! Jump targets are absolute instruction indexes in the same function.

pub type Reg = u16;

/// Which built-in wanted a whole number (for the error message of `CheckInt`).
pub const WANT_FOR: u8 = 0;
pub const WANT_EXIT: u8 = 1;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Op {
    Move { dst: Reg, src: Reg },
    LoadInt { dst: Reg, v: i32 },
    LoadConst { dst: Reg, k: u32 },
    LoadNothing { dst: Reg },
    LoadBool { dst: Reg, v: bool },

    /// A local that may not have a value yet (R204 "used before it gets a value").
    CheckLocal { r: Reg },
    /// A top-level read of a global that may not exist yet (R203 "There is no variable").
    CheckGlobal { r: Reg },
    /// A top-level assignment to a global that may not exist yet ("... to change yet").
    CheckAssign { r: Reg },
    /// Read a global from inside a function (checks that it exists).
    GetGlobal { dst: Reg, slot: Reg },
    /// Assign a global from inside a function (checks that it exists).
    SetGlobal { slot: Reg, src: Reg },

    // Arithmetic. The int and float cases are inline; everything else goes to interp::op_*.
    Add { dst: Reg, a: Reg, b: Reg },
    Sub { dst: Reg, a: Reg, b: Reg },
    Mul { dst: Reg, a: Reg, b: Reg },
    Div { dst: Reg, a: Reg, b: Reg },
    Mod { dst: Reg, a: Reg, b: Reg },
    Pow { dst: Reg, a: Reg, b: Reg },
    /// Arithmetic with a small whole number on the right.
    AddI { dst: Reg, a: Reg, v: i32 },
    SubI { dst: Reg, a: Reg, v: i32 },
    MulI { dst: Reg, a: Reg, v: i32 },
    DivI { dst: Reg, a: Reg, v: i32 },
    ModI { dst: Reg, a: Reg, v: i32 },
    /// A small whole number on the left: `v + b`, `v * b` (errors keep that order).
    AddIL { dst: Reg, v: i32, b: Reg },
    MulIL { dst: Reg, v: i32, b: Reg },
    /// `x += v`: numbers add, text joins (in place when nobody else holds the text), lists grow.
    AddTo { dst: Reg, a: Reg, b: Reg },
    AddToI { dst: Reg, a: Reg, v: i32 },
    Neg { dst: Reg, src: Reg },
    Not { dst: Reg, src: Reg },
    /// Copy a truth, or fail with R207 if it isn't one.
    ToBool { dst: Reg, src: Reg },

    // Comparisons that produce a truth.
    Eq { dst: Reg, a: Reg, b: Reg },
    Ne { dst: Reg, a: Reg, b: Reg },
    Lt { dst: Reg, a: Reg, b: Reg },
    Le { dst: Reg, a: Reg, b: Reg },
    Gt { dst: Reg, a: Reg, b: Reg },
    Ge { dst: Reg, a: Reg, b: Reg },
    EqI { dst: Reg, a: Reg, v: i32 },
    NeI { dst: Reg, a: Reg, v: i32 },
    LtI { dst: Reg, a: Reg, v: i32 },
    LeI { dst: Reg, a: Reg, v: i32 },
    GtI { dst: Reg, a: Reg, v: i32 },
    GeI { dst: Reg, a: Reg, v: i32 },
    In { dst: Reg, a: Reg, b: Reg },
    NotIn { dst: Reg, a: Reg, b: Reg },

    // Control flow.
    Jump { t: u32 },
    /// Jump when `r` is true / false (R207 if it is not a truth).
    JumpIf { r: Reg, t: u32 },
    JumpIfNot { r: Reg, t: u32 },
    /// `a and b` as a value: when `r` is false, set dst = false and jump.
    AndJump { r: Reg, dst: Reg, t: u32 },
    /// `a or b` as a value: when `r` is true, set dst = true and jump.
    OrJump { r: Reg, dst: Reg, t: u32 },

    // Superinstructions: compare and branch in one step. `J<op>` jumps when the comparison
    // holds, `JN<op>` when it does not (errors still name the operator as written).
    JEq { a: Reg, b: Reg, t: u32 },
    JNe { a: Reg, b: Reg, t: u32 },
    JLt { a: Reg, b: Reg, t: u32 },
    JNLt { a: Reg, b: Reg, t: u32 },
    JLe { a: Reg, b: Reg, t: u32 },
    JNLe { a: Reg, b: Reg, t: u32 },
    JGt { a: Reg, b: Reg, t: u32 },
    JNGt { a: Reg, b: Reg, t: u32 },
    JGe { a: Reg, b: Reg, t: u32 },
    JNGe { a: Reg, b: Reg, t: u32 },
    JEqI { a: Reg, v: i32, t: u32 },
    JNeI { a: Reg, v: i32, t: u32 },
    JLtI { a: Reg, v: i32, t: u32 },
    JNLtI { a: Reg, v: i32, t: u32 },
    JLeI { a: Reg, v: i32, t: u32 },
    JNLeI { a: Reg, v: i32, t: u32 },
    JGtI { a: Reg, v: i32, t: u32 },
    JNGtI { a: Reg, v: i32, t: u32 },
    JGeI { a: Reg, v: i32, t: u32 },
    JNGeI { a: Reg, v: i32, t: u32 },
    /// `if a % m == 0` / `!= 0` in one step: jump when a % m is (JDivI) or is not (JNDivI) 0.
    JDivI { a: Reg, m: i32, t: u32 },
    JNDivI { a: Reg, m: i32, t: u32 },

    // Calls. Arguments sit in consecutive registers starting at `args`; a user function's
    // frame starts right there, so the arguments become its parameters without a copy.
    Call { f: u16, args: Reg, dst: Reg },
    CallBuiltin { id: u8, args: Reg, n: u16, dst: Reg },
    Ret { src: Reg },
    RetNothing,
    /// `exit(code)` (the register holds a whole number, already checked).
    Halt { r: Reg },
    HaltZero,

    // Loops.
    /// `for v in a..b`: registers c (the counter) and c+1 (the end) are ints. If c < end,
    /// set var = c and fall into the body, else jump to t (the exit).
    ForPrep { c: Reg, var: Reg, t: u32 },
    /// The bottom of a `for v in a..b`: c += 1; if c < end, set var = c and jump to t.
    ForStep { c: Reg, var: Reg, t: u32 },
    /// `repeat n`: counter in c. If c <= 0 jump to t (the exit).
    RepeatPrep { c: Reg, t: u32 },
    /// The bottom of a `repeat`: c -= 1; if c > 0 jump to t (the body).
    RepeatStep { c: Reg, t: u32 },
    /// `for x in xs`: turn register `it` into a private list of the items (a copy of the list,
    /// or the characters of text) and set `it+1` to 0.
    IterPrep { it: Reg },
    /// The top of a `for x in xs`: if there is another item, put it in var, else jump to t.
    IterNext { it: Reg, var: Reg, t: u32 },
    CheckInt { r: Reg, what: u8 },
    CheckRepeat { r: Reg },

    // Data.
    NewList { dst: Reg, start: Reg, n: u16 },
    /// Text interpolation: turn n registers into text and join them.
    Concat { dst: Reg, start: Reg, n: u16 },
    IndexGet { dst: Reg, x: Reg, i: Reg },
    IndexSet { x: Reg, i: Reg, v: Reg },
    Remove { x: Reg, v: Reg },

    // Statements.
    Print { start: Reg, n: u16, nl: bool },
    PrintConst { k: u32 },
    Sleep { r: Reg },
    /// Fail with "This assert failed: <consts[k]>".
    AssertFail { k: u32 },
    /// `assert x <op> y` in `potato test`: on failure, the hint shows both sides.
    AssertCmp { op: u8, x: Reg, y: Reg, k: u32 },
}

impl Op {
    /// The jump target of a jump-like instruction.
    pub fn target_mut(&mut self) -> Option<&mut u32> {
        use Op::*;
        match self {
            Jump { t }
            | JumpIf { t, .. }
            | JumpIfNot { t, .. }
            | AndJump { t, .. }
            | OrJump { t, .. }
            | JEq { t, .. }
            | JNe { t, .. }
            | JLt { t, .. }
            | JNLt { t, .. }
            | JLe { t, .. }
            | JNLe { t, .. }
            | JGt { t, .. }
            | JNGt { t, .. }
            | JGe { t, .. }
            | JNGe { t, .. }
            | JEqI { t, .. }
            | JNeI { t, .. }
            | JLtI { t, .. }
            | JNLtI { t, .. }
            | JLeI { t, .. }
            | JNLeI { t, .. }
            | JGtI { t, .. }
            | JNGtI { t, .. }
            | JGeI { t, .. }
            | JNGeI { t, .. }
            | JDivI { t, .. }
            | JNDivI { t, .. }
            | ForPrep { t, .. }
            | ForStep { t, .. }
            | RepeatPrep { t, .. }
            | RepeatStep { t, .. }
            | IterNext { t, .. } => Some(t),
            _ => None,
        }
    }

    /// Point a jump at `to` (used to patch forward jumps).
    pub fn set_target(&mut self, to: u32) {
        match self.target_mut() {
            Some(t) => *t = to,
            None => panic!("not a jump: {:?}", self),
        }
    }
}
