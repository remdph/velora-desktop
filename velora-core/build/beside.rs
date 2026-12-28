// Included by the build scripts of the components that bring a program or a library of others.

/// Puts a file beside the programs, where they look for it.
#[allow(dead_code)]
fn beside(folder: &str, name: &str) -> Option<()> {
    beside_as(folder, name, name)
}

/// The same with another name.
fn beside_as(folder: &str, own: &str, name: &str) -> Option<()> {
    let from = std::path::Path::new(folder).join(own);
    println!("cargo:rerun-if-changed={}", from.display());
    // Somewhere inside target/debug/build.
    let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR")?);
    let to = out.ancestors().find(|p| p.ends_with("build"))?.with_file_name(name);
    let same = std::fs::read(&from).ok()? == std::fs::read(&to).unwrap_or_default();
    if !same && std::fs::copy(&from, &to).is_err() {
        // In use: it can be moved out of the way, but not written over.
        let _ = std::fs::rename(&to, to.with_extension("old"));
        std::fs::copy(&from, &to).expect("beside the programs");
    }
    Some(())
}
