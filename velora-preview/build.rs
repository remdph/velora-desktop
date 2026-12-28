include!("../velora-core/build/component.rs");
include!("../velora-core/build/beside.rs");

fn main() {
    component("Preview");
    beside("pdfium", "velora-pdfium.dll");
    beside("pdfium", "velora-pdfium-license.txt");
}
