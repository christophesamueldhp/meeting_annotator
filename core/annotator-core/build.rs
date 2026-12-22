use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-env-changed=CC");
    println!("cargo:rerun-if-env-changed=MACOSX_DEPLOYMENT_TARGET");

    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("macos") {
        return;
    }

    // whisper-rs-sys's Metal backend uses ObjC @available, emitting ___isPlatformVersionAtLeast,
    // which lives in libclang_rt.osx.a and is omitted when rustc links with -nodefaultlibs.
    let clang = std::env::var("CC").unwrap_or_else(|_| "clang".to_owned());
    let Ok(output) = Command::new(clang).arg("--print-resource-dir").output() else {
        return;
    };
    if !output.status.success() {
        return;
    }
    let resource_dir = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    if resource_dir.is_empty() {
        return;
    }
    let darwin_dir = PathBuf::from(resource_dir).join("lib").join("darwin");
    if darwin_dir.join("libclang_rt.osx.a").is_file() {
        println!("cargo:rustc-link-search=native={}", darwin_dir.display());
        println!("cargo:rustc-link-lib=static=clang_rt.osx");
    }
}
