use std::process::ExitCode;

#[derive(clap::Args)]
pub struct Args {
    /// Talk over standard input and output, which it always does; for language clients that pass it
    #[arg(long)]
    _stdio: bool,
}

/// The language server is linked only into 64-bit builds; `Cargo.toml` names
/// the same condition for the `fracht-lsp` dependency.
#[cfg(target_pointer_width = "64")]
pub fn lsp() -> crate::Result<ExitCode> {
    use fracht_lsp::Ending;
    use fracht_ops::home::Home;

    // Without a home directory, its `config.toml` and `credentials.toml` are not served.
    let home = Home::from_env().ok().map(|home| home.root().to_owned());
    let input = std::io::stdin().lock();
    let ending = fracht_lsp::serve(input, std::io::stdout().lock(), home)?;
    Ok(if ending == Ending::Exit { ExitCode::SUCCESS } else { ExitCode::FAILURE })
}

#[cfg(not(target_pointer_width = "64"))]
pub fn lsp() -> crate::Result<ExitCode> {
    Err("the language server is not part of 32-bit builds of fracht; \
         run `fracht lsp` from a 64-bit build (x86_64 or arm64)"
        .into())
}
