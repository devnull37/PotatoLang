//! PotatoLang 1.0 "Russet": the old lexer and parser, kept only so `potato migrate` can read
//! 1.0 programs and rewrite them in 2.0 "Yukon" syntax. Nothing else uses this module.

pub mod ast;
pub mod builtins;
pub mod lexer;
pub mod parser;
