//! P9 corpus driver while the coordinating CLI agent installs the main dispatch hook.
//! cargo run --release --example yukon_asm -- bake FILE --to asm --run
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let exit = potatolang::yukon::type_cli::dispatch(&args)
        .or_else(|| potatolang::backends::asm::dispatch(&args))
        .unwrap_or(2);
    std::process::exit(exit);
}
