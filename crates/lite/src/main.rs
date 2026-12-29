#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

fn main() {
    let mut args = std::env::args().skip(1).peekable();
    if args
        .peek()
        .is_some_and(|a| matches!(a.as_str(), "--version" | "-V"))
    {
        println!("{}", env!("CARGO_PKG_VERSION"));
        return;
    }
    if let Err(error) =
        monoize_lite::dispatch_cli(args, true).and_then(|run| run.map_or(Ok(()), monoize_lite::run))
    {
        eprintln!(
            "{}",
            monoize_lite::term::format_cli_error(&error, monoize_lite::term::stderr_color())
        );
        std::process::exit(1);
    }
}
