#![cfg_attr(windows, windows_subsystem = "windows")]
#[cfg(windows)]
mod ui;

fn version_line() -> String {
    format!(
        "Koma {} ({}) {}",
        env!("CARGO_PKG_VERSION"),
        env!("KOMA_GIT_SHA"),
        env!("KOMA_TARGET")
    )
}

fn handle_cli() -> bool {
    use std::io::Write;
    let mut args = std::env::args_os().skip(1);
    let Some(first) = args.next() else {
        return false;
    };
    if first == "--version" || first == "-V" {
        println!("{}", version_line());
        return true;
    }
    if first != "--version-file" {
        return false;
    }
    let Some(path) = args.next().filter(|_| args.next().is_none()) else {
        std::process::exit(2)
    };
    let outcome =
        std::fs::File::create_new(&path).and_then(|mut file| writeln!(file, "{}", version_line()));
    if outcome.is_err() {
        eprintln!("Choose a new, writable file for the Koma version.");
        std::process::exit(2);
    }
    true
}

#[cfg(windows)]
fn main() {
    if handle_cli() {
        return;
    }
    ui::run()
}

#[cfg(not(windows))]
fn main() {
    if handle_cli() {
        return;
    }
    eprintln!("Koma requires Windows x64.");
    std::process::exit(1)
}
