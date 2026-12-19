use std::fs;
use std::io::{self, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::Parser;
use fracht_registry::config::InvalidToken;
use fracht_registry::{BaseUrl, ServeError, ServerConfig, Token, parse_tokens, serve};

const TOKEN_ENV: &str = "FRACHT_REGISTRY_TOKEN";

#[derive(Parser)]
#[command(version = fracht_core::brand::version(), about = "Serves a fracht package registry and its publish API")]
struct Cli {
    /// Directory for the index and the archives; created if it does not exist
    #[arg(long, value_name = "DIR")]
    data: PathBuf,

    /// Address to listen on, for example 127.0.0.1:8080
    #[arg(long, value_name = "ADDR:PORT")]
    listen: String,

    /// URL under which clients reach this server, for example https://registry.example.com
    #[arg(long, value_name = "URL")]
    base_url: BaseUrl,

    #[arg(
        long,
        value_name = "PATH",
        help = format!(
            "File with the accepted tokens, one per line. A token can also be given in the \
             {TOKEN_ENV} environment variable. Without any token, publishing is disabled"
        )
    )]
    token_file: Option<PathBuf>,

    /// Require a token for downloads as well, not only for publishing
    #[arg(long)]
    require_token_for_reads: bool,
}

#[derive(Debug, thiserror::Error)]
enum Error {
    #[error("cannot read the token file `{}`: {source}", path.display())]
    TokenFile { path: PathBuf, source: io::Error },
    #[error("the token file `{}` is invalid: {source}", path.display())]
    TokenFileContents { path: PathBuf, source: InvalidToken },
    #[error("the token file `{}` holds no token; write one token per line", path.display())]
    TokenFileEmpty { path: PathBuf },
    #[error("the environment variable {TOKEN_ENV} is invalid: {0}")]
    TokenVariable(InvalidToken),
    #[error("the environment variable {TOKEN_ENV} is not valid Unicode")]
    TokenVariableEncoding,
    #[error("cannot listen on `{addr}`: {source}")]
    Listen { addr: String, source: io::Error },
    #[error(transparent)]
    Serve(#[from] ServeError),
}

fn main() -> ExitCode {
    match run(Cli::parse()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            let _ = writeln!(io::stderr(), "error: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run(cli: Cli) -> Result<(), Error> {
    let mut config = ServerConfig::new(cli.data, cli.base_url);
    config.tokens = tokens(cli.token_file.as_deref())?;
    config.require_token_for_reads = cli.require_token_for_reads;

    let listener = TcpListener::bind(&cli.listen)
        .map_err(|source| Error::Listen { addr: cli.listen.clone(), source })?;
    let server = serve(listener, &config)?;

    let _ = writeln!(
        io::stderr(),
        "serving `{}` on {} as {}",
        config.data_dir.display(),
        server.local_addr(),
        config.base_url
    );
    if config.tokens.is_empty() {
        let _ = writeln!(io::stderr(), "no token is configured: publishing is disabled");
    }
    server.wait();
    Ok(())
}

fn tokens(token_file: Option<&Path>) -> Result<Vec<Token>, Error> {
    let mut tokens = Vec::new();
    if let Some(path) = token_file {
        let text = fs::read_to_string(path)
            .map_err(|source| Error::TokenFile { path: path.to_owned(), source })?;
        let from_file = parse_tokens(&text)
            .map_err(|source| Error::TokenFileContents { path: path.to_owned(), source })?;
        if from_file.is_empty() {
            return Err(Error::TokenFileEmpty { path: path.to_owned() });
        }
        tokens.extend(from_file);
    }
    match std::env::var(TOKEN_ENV) {
        Ok(token) => tokens.push(token.parse().map_err(Error::TokenVariable)?),
        Err(std::env::VarError::NotPresent) => {}
        Err(std::env::VarError::NotUnicode(_)) => return Err(Error::TokenVariableEncoding),
    }
    Ok(tokens)
}
