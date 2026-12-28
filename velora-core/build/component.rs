// Included by the build script of every component: manifest, icon and version information.

fn component(name: &str) {
    let core = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../velora-core");
    let manifest = core.join("app.manifest");
    println!("cargo:rerun-if-changed={}", manifest.display());
    println!("cargo:rerun-if-changed={}", core.join("build/component.rs").display());
    println!("cargo:rerun-if-changed=assets/icon.ico");
    println!("cargo:rustc-link-arg-bins=/MANIFEST:EMBED");
    println!("cargo:rustc-link-arg-bins=/MANIFESTUAC:NO");
    println!("cargo:rustc-link-arg-bins=/MANIFESTINPUT:{}", manifest.display());
    // The description is the name Windows shows in Task Manager, and Velora in its bar and dock.
    winresource::WindowsResource::new()
        .set_icon("assets/icon.ico")
        .set("FileDescription", name)
        .set("ProductName", "Velora Desktop")
        .compile()
        .expect("resources");
}
