use std::process::Command;

fn main() {
    println!("cargo:rerun-if-env-changed=KOMA_GIT_SHA");
    println!("cargo:rerun-if-changed=koma.rc");
    println!("cargo:rerun-if-changed=assets/brand/koma.ico");
    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        let version = env!("CARGO_PKG_VERSION");
        let (numbers, _) = version.split_once('-').unwrap_or((version, ""));
        let numeric = numbers.replace('.', ",");
        let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
        std::fs::write(
            out.join("koma-version.h"),
            format!(
                "#define KOMA_NUMERIC_VERSION {numeric},0\n\
                 #define KOMA_FILE_VERSION \"{numbers}.0\"\n\
                 #define KOMA_PRODUCT_VERSION \"{version}\"\n"
            ),
        )
        .unwrap();
        embed_resource::compile("koma.rc", embed_resource::NONE)
            .manifest_required()
            .expect("Koma requires Windows icon and version resources");
    }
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
