fn main(){ let h = std::fs::read_to_string(std::env::args().nth(1).unwrap()).unwrap(); print!("{}", potatolang::backends::asm::harness_source(&h, false)); }
