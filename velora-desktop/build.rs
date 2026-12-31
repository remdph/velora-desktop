include!("../velora-core/build/component.rs");
include!("../velora-core/build/beside.rs");

fn main() {
    component("Velora Desktop");
    // The licence goes with the programs, and those of the libraries they are made with.
    beside_as("..", "LICENSE", "velora-desktop-license.txt");
    beside("../velora-core/licenses", "velora-libraries-license.txt");
    // And what Velora says in other languages.
    println!("cargo:rerun-if-changed=../velora-core/languages");
    for file in std::fs::read_dir("../velora-core/languages").unwrap().flatten() {
        beside("../velora-core/languages", &file.file_name().to_string_lossy());
    }
}
