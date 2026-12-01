//! Developer tasks for the workspace. Run `cargo run -p xtask -- help`.

mod gen_blockdata;

use std::process::ExitCode;

const USAGE: &str = "\
usage: cargo run -p xtask -- <task>

tasks:
  gen-blockdata [--versions V1,V2,...] [--ref GIT_REF]
      Download PrismarineJS minecraft-data (MIT) into target/xtask-cache and write the compact
      per-version block tables into crates/blockdata/data/. `latest` in --versions means the
      newest release minecraft-data has. Default versions: 1.13.2,1.16.5,1.18.2,1.20.4,1.21.11,latest.
      --ref pins a minecraft-data branch, tag or commit (default: master).
  help
      Print this message.";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.first().map(String::as_str) {
        Some("gen-blockdata") => gen_blockdata::run(args.get(1..).unwrap_or_default()),
        Some("help" | "--help" | "-h") => {
            println!("{USAGE}");
            Ok(())
        }
        _ => Err(format!("unknown or missing task\n\n{USAGE}")),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("error: {message}");
            ExitCode::FAILURE
        }
    }
}
