#![cfg_attr(windows, windows_subsystem = "windows")]
#[cfg(any(windows, target_os = "macos"))]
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
    let args: Vec<_> = std::env::args_os()
        .skip(1)
        .filter(|arg| {
            !(cfg!(target_os = "macos") && arg.to_str().is_some_and(|s| s.starts_with("-psn_")))
        })
        .collect();
    let mut args = args.into_iter();
    let Some(first) = args.next() else {
        return false;
    };
    if first == "--version" || first == "-V" {
        println!("{}", version_line());
        return true;
    }
    #[cfg(any(windows, target_os = "macos"))]
    if first == koma_desktop::update::FINISH {
        if let Some(program) = args.next() {
            koma_desktop::update::take_over(std::path::Path::new(&program));
        }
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

#[cfg(any(windows, target_os = "macos"))]
fn main() {
    if handle_cli() {
        return;
    }
    ui::run()
}

#[cfg(not(any(windows, target_os = "macos")))]
fn main() {
    if handle_cli() {
        return;
    }
    eprintln!("Koma requires Windows x64 or macOS.");
    std::process::exit(1)
}
