include!("../velora-core/build/component.rs");

fn main() {
    component("Velora");
    languages();
}

/// The installer runs before the files with the languages are there, so it has its own texts inside, and no others.
fn languages() {
    let (core, out) = (std::path::Path::new("../velora-core"), std::env::var("OUT_DIR").unwrap());
    let sources = ["src/install.rs", "src/moves.rs", "src/main.rs", "../velora-core/src/releases.rs", "../velora-core/src/progress.rs"];
    let says: String = sources.iter().map(|s| std::fs::read_to_string(s).unwrap()).collect();
    println!("cargo:rerun-if-changed={}", core.join("languages").display());
    sources.iter().for_each(|s| println!("cargo:rerun-if-changed={s}"));
    let mut all = String::from("&[\n");
    for file in std::fs::read_dir(core.join("languages")).unwrap().flatten() {
        let name = file.file_name().to_string_lossy().into_owned();
        let Some(code) = name.strip_prefix("velora-").and_then(|n| n.strip_suffix("-language.txt")) else { continue };
        let text = std::fs::read_to_string(file.path()).unwrap();
        let is_said = |line: &&str| line.split('\t').next().is_some_and(|en| says.contains(&format!("\"{en}\"")));
        all += &format!("({code:?}, {:?}),\n", text.lines().filter(is_said).collect::<Vec<_>>().join("\n"));
    }
    std::fs::write(std::path::Path::new(&out).join("languages.rs"), all + "]").unwrap();
}
