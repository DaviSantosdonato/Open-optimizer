//! If Open Optimizer is still open while it is being rebuilt, Windows locks its .exe and the
//! linker can't replace it. A running .exe can still be renamed, so move it aside first.

fn main() {
    // watch every source file (a folder alone only changes when files are added or removed)
    let mut stack = vec![std::path::PathBuf::from("src")];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else {
                println!("cargo:rerun-if-changed={}", p.display());
            }
        }
    }
    println!("cargo:rerun-if-changed=build.rs");
    // The commit being built, for the updates (src/update.rs): GitHub Actions says it, a local
    // build asks git. OO_COMMIT_OVERRIDE pretends to be another one (testing the update flow).
    println!("cargo:rerun-if-env-changed=OO_COMMIT_OVERRIDE");
    println!("cargo:rerun-if-env-changed=GITHUB_SHA");
    println!("cargo:rerun-if-changed=.git/HEAD");
    if let Ok(head) = std::fs::read_to_string(".git/HEAD") {
        if let Some(r) = head.trim().strip_prefix("ref: ") {
            println!("cargo:rerun-if-changed=.git/{r}");
        }
    }
    println!("cargo:rerun-if-changed=.git/packed-refs");
    let git = |args: &[&str]| {
        std::process::Command::new("git").args(args).output().ok().filter(|o| o.status.success()).map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
    };
    let commit = std::env::var("OO_COMMIT_OVERRIDE")
        .ok()
        .or_else(|| std::env::var("GITHUB_SHA").ok())
        .or_else(|| git(&["rev-parse", "HEAD"]))
        .filter(|c| !c.is_empty())
        .unwrap_or_else(|| "dev".into());
    let date = git(&["log", "-1", "--format=%cI"]).unwrap_or_default();
    println!("cargo:rustc-env=OO_COMMIT={commit}");
    println!("cargo:rustc-env=OO_COMMIT_DATE={date}");
    println!("cargo:rerun-if-changed=assets/icon.ico");
    // The .exe icon: what Explorer, desktop shortcuts and the pinned taskbar button show.
    #[cfg(windows)]
    {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/icon.ico");
        res.set("ProductName", "Open Optimizer");
        res.set("FileDescription", "Open Optimizer");
        if let Err(e) = res.compile() {
            println!("cargo:warning=build.rs: icon not embedded: {e}");
        }
    }
    let Ok(out) = std::env::var("OUT_DIR") else { return };
    // OUT_DIR = target/<profile>/build/<pkg>[-<hash> | /<hash>]/out → target/<profile>
    let Some(profile_dir) = std::path::Path::new(&out)
        .ancestors()
        .find(|a| a.file_name().is_some_and(|n| n == "build"))
        .and_then(|b| b.parent())
    else {
        return;
    };
    let exe = profile_dir.join("open_optimizer.exe");
    if std::env::var_os("OO_BUILD_DEBUG").is_some() {
        println!("cargo:warning=build.rs: exe={} exists={}", exe.display(), exe.exists());
    }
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
