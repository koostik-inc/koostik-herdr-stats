//! `sample` prints one JSON reading for the mod; `install` / `uninstall` put
//! the mod in the Herdr desktop app's sidebar and take it out again.

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
compile_error!("herdr-stats can read the load of Windows, Linux and macOS only");

mod install;
mod layout;
mod stats;

use std::{process::ExitCode, time::Duration};

const USAGE: &str = "\
Usage:
  herdr-stats install       add the bars to the Herdr app's sidebar (Herdr must be open)
  herdr-stats uninstall     remove them
  herdr-stats sample [ms]   print one reading as JSON, measured over ms (default 1000)";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let result = match args[..] {
        ["sample"] => sample(1000),
        ["sample", ms] => match ms.parse() {
            Ok(ms @ 100..=10_000) => sample(ms),
            _ => Err("sample takes 100 to 10000 milliseconds".into()),
        },
        ["install"] => install::install(),
        ["uninstall"] => install::uninstall(),
        ["--help" | "-h" | "help"] => {
            println!("{USAGE}");
            Ok(())
        }
        _ => Err(USAGE.into()),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

fn sample(ms: u64) -> Result<(), Box<dyn std::error::Error>> {
    let reading = stats::sample(Duration::from_millis(ms))?;
    println!("{}", serde_json::to_string(&reading)?);
    Ok(())
}
