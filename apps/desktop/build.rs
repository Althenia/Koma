use std::process::Command;

fn main() {
    println!("cargo:rerun-if-env-changed=KOMA_GIT_SHA");
    let sha = std::env::var("KOMA_GIT_SHA")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .or_else(|| {
            Command::new("git")
                .args(["rev-parse", "--short=12", "HEAD"])
                .output()
                .ok()
                .filter(|o| o.status.success())
                .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
                .filter(|s| !s.is_empty())
        })
        .unwrap_or_else(|| "unknown".to_string());
    let target = std::env::var("TARGET").unwrap_or_else(|_| "x86_64-pc-windows-msvc".to_string());
    println!("cargo:rustc-env=KOMA_GIT_SHA={sha}");
    println!("cargo:rustc-env=KOMA_TARGET={target}");
}
