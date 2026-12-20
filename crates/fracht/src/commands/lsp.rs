use std::io;
use std::process::ExitCode;

use fracht_lsp::Ending;
use fracht_ops::home::Home;

/// Without a home directory, its `config.toml` and `credentials.toml` are not served.
pub fn lsp() -> crate::Result<ExitCode> {
    let home = Home::from_env().ok().map(|home| home.root().to_owned());
    let ending = fracht_lsp::serve(io::stdin().lock(), io::stdout().lock(), home)?;
    Ok(if ending == Ending::Exit { ExitCode::SUCCESS } else { ExitCode::FAILURE })
}
