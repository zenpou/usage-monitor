use std::{env, path::PathBuf, process::Command};
fn main() {
    println!("cargo:rerun-if-changed=UsageMonitor.ico");
    println!("cargo:rerun-if-changed=icon.rc");
    if env::var("CARGO_CFG_TARGET_OS").unwrap() != "windows" {
        return;
    }
    let sdk = PathBuf::from(env::var_os("ProgramFiles(x86)").unwrap()).join("Windows Kits/10/bin");
    let rc = std::fs::read_dir(sdk)
        .unwrap()
        .flatten()
        .map(|e| e.path().join("x64/rc.exe"))
        .filter(|p| p.is_file())
        .max()
        .expect("Windows SDK rc.exe");
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("icon.res");
    assert!(
        Command::new(rc)
            .arg("/nologo")
            .arg("/fo")
            .arg(&out)
            .arg("icon.rc")
            .status()
            .unwrap()
            .success()
    );
    println!("cargo:rustc-link-arg-bin=usage-monitor={}", out.display());
}
