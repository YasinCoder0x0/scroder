use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=resources/scroder.rc");
    println!("cargo:rerun-if-changed=resources/Scroder.ico");
    println!("cargo:rerun-if-env-changed=CARGO_PKG_VERSION");

    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let Some(rc) = find_rc() else {
        println!("cargo:warning=rc.exe was not found; compiling without an application icon");
        return;
    };

    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR is set by cargo"));
    let res_file = out_dir.join("scroder.res");
    let manifest_dir =
        PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap_or_else(|_| ".".to_string()));

    // resources/scroder.rc is a template: the version shown in the file's
    // Properties comes from Cargo.toml, so the two can never disagree.
    let Ok(template) = std::fs::read_to_string(manifest_dir.join("resources").join("scroder.rc"))
    else {
        println!("cargo:warning=resources/scroder.rc is missing; compiling without it");
        return;
    };
    let version = env::var("CARGO_PKG_VERSION").unwrap_or_default();
    let number = |key: &str| {
        env::var(key)
            .ok()
            .and_then(|v| v.parse::<u16>().ok())
            .unwrap_or(0)
    };
    let commas = format!(
        "{},{},{},0",
        number("CARGO_PKG_VERSION_MAJOR"),
        number("CARGO_PKG_VERSION_MINOR"),
        number("CARGO_PKG_VERSION_PATCH")
    );
    // Resource scripts use C string escapes, so backslashes are doubled.
    let icon = manifest_dir
        .join("resources")
        .join("Scroder.ico")
        .display()
        .to_string()
        .replace('\\', "\\\\");
    let script = template
        .replace("@ICON@", &icon)
        .replace("@VERSION_COMMAS@", &commas)
        .replace("@VERSION@", &version);
    let rc_file = out_dir.join("scroder.rc");
    if std::fs::write(&rc_file, script).is_err() {
        println!("cargo:warning=could not write the resource script; compiling without it");
        return;
    }

    let status = Command::new(&rc)
        .current_dir(&manifest_dir)
        .arg("/nologo")
        .arg("/fo")
        .arg(&res_file)
        .arg(&rc_file)
        .status();

    match status {
        Ok(status) if status.success() && res_file.exists() => {
            println!("cargo:rustc-link-arg={}", res_file.display());
        }
        _ => {
            println!("cargo:warning=compiling the icon resource failed; continuing without it");
        }
    }
}

fn find_rc() -> Option<PathBuf> {
    if let Ok(bin) = env::var("WindowsSdkVerBinPath") {
        let candidate = Path::new(&bin).join("rc.exe");
        if candidate.exists() {
            return Some(candidate);
        }
    }

    if let Ok(sdk) = env::var("WindowsSdkDir") {
        let bin = Path::new(&sdk).join("bin");
        if let Ok(entries) = std::fs::read_dir(&bin) {
            let mut versions: Vec<PathBuf> = entries
                .flatten()
                .map(|entry| entry.path())
                .filter(|path| path.is_dir())
                .collect();
            versions.sort();
            for version in versions.into_iter().rev() {
                let candidate = version.join("x64").join("rc.exe");
                if candidate.exists() {
                    return Some(candidate);
                }
            }
        }
    }

    // Last resort: rely on PATH (works when started from a Developer prompt).
    let probe = Command::new("rc.exe").arg("/?").output();
    if probe.is_ok() {
        return Some(PathBuf::from("rc.exe"));
    }

    let standard = Path::new(r"C:\Program Files (x86)\Windows Kits\10\bin");
    if let Ok(entries) = std::fs::read_dir(standard) {
        let mut versions: Vec<PathBuf> = entries
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.is_dir())
            .collect();
        versions.sort();
        for version in versions.into_iter().rev() {
            let candidate = version.join("x64").join("rc.exe");
            if candidate.exists() {
                return Some(candidate);
            }
        }
    }

    None
}
