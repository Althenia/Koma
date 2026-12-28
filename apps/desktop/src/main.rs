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
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--version" || arg == "-V" {
            println!("{}", version_line());
            return true;
        }
        if arg == "--version-file" {
            if let Some(path) = args.next() {
                if let Err(err) = std::fs::write(&path, format!("{}\n", version_line())) {
                    eprintln!("Failed to write version file: {err}");
                    std::process::exit(2);
                }
                return true;
            }
            std::process::exit(2);
        }
    }
    false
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
