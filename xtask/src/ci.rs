use crate::shell::{self, Result, cargo};
use crate::third_party;

pub fn run() -> Result<()> {
    shell::run(cargo().args(["fmt", "--all", "--check"]))?;
    shell::run(cargo().args(["clippy", "--workspace", "--all-targets", "--", "-D", "warnings"]))?;
    shell::run(cargo().args(["test", "--workspace"]))?;
    third_party::run(&["--check".to_owned()])?;
    if shell::on_path("cargo-deny") {
        shell::run(cargo().args(["deny", "check"]))?;
    } else {
        println!("skipped licence and advisory check: cargo-deny is not installed");
    }
    Ok(())
}
