//! If Open Optimizer is still open while it is being rebuilt, Windows locks its .exe and the
//! linker can't replace it. A running .exe can still be renamed, so move it aside first.

fn main() {
    println!("cargo:rerun-if-changed=src");
    println!("cargo:rerun-if-changed=build.rs");
    let Ok(out) = std::env::var("OUT_DIR") else { return };
    // OUT_DIR = target/<profile>/build/<pkg>-<hash>/out → target/<profile>
    let Some(profile_dir) = std::path::Path::new(&out).ancestors().nth(3) else { return };
    let exe = profile_dir.join("open_optimizer.exe");
    if exe.exists() {
        for i in 0..20 {
            let old = profile_dir.join(format!("open_optimizer.old{i}.exe"));
            let _ = std::fs::remove_file(&old); // fails harmlessly if that copy is still running
            if !old.exists() && std::fs::rename(&exe, &old).is_ok() {
                break;
            }
        }
    }
}
