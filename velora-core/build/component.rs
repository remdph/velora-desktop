// Included by the build script of every component: manifest, icon and version information.

// The version is written when the program is published, in this room. With it inside from the beginning, every program
// would be a different file in each version, even those that have not changed.
#[allow(dead_code)]
fn component(name: &str) {
    resources(name, "0.0.0-unreleased", &[]);
}

fn resources(name: &str, version: &str, more: &[(&str, &str)]) {
    let core = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../velora-core");
    let manifest = core.join("app.manifest");
    println!("cargo:rerun-if-changed={}", manifest.display());
    println!("cargo:rerun-if-changed={}", core.join("build/component.rs").display());
    println!("cargo:rerun-if-changed=assets/icon.ico");
    println!("cargo:rustc-link-arg-bins=/MANIFEST:EMBED");
    println!("cargo:rustc-link-arg-bins=/MANIFESTUAC:NO");
    println!("cargo:rustc-link-arg-bins=/MANIFESTINPUT:{}", manifest.display());
    // The description is the name Windows shows in Task Manager, and Velora in its bar and dock.
    let mut all = winresource::WindowsResource::new();
    all.set_icon("assets/icon.ico").set("FileDescription", name).set("ProductName", "Velora Desktop");
    all.set("FileVersion", version).set("ProductVersion", version);
    for (key, value) in more {
        all.set(key, value);
    }
    all.compile().expect("resources");
}
