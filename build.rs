//! Records the compiler version for `--version` and `telly_build_info`.
use std::process::Command;

fn main() {
    let rustc = std::env::var("RUSTC").unwrap_or_else(|_| "rustc".into());
    let v = Command::new(rustc)
        .arg("--version")
        .output()
        .ok()
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .and_then(|s| s.split_whitespace().nth(1).map(|v| format!("rustc{v}")))
        .unwrap_or_else(|| "rustc".into());
    println!("cargo:rustc-env=TELLY_RUSTC_VERSION={v}");
    println!("cargo:rerun-if-changed=build.rs");
}
