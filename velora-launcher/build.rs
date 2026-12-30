include!("../velora-core/build/component.rs");

fn main() {
    let more = [("CompanyName", "Velora"), ("OriginalFilename", "VeloraSetup.exe"), ("LegalCopyright", "GNU General Public License 3.0 or later")];
    resources("Velora Setup", env!("CARGO_PKG_VERSION"), &more);
}
