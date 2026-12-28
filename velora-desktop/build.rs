include!("../velora-core/build/component.rs");
include!("../velora-core/build/beside.rs");

fn main() {
    component("Velora Desktop");
    // The licence goes with the programs, and those of the libraries they are made with.
    beside_as("..", "LICENSE", "velora-desktop-license.txt");
    beside("../velora-core/licenses", "velora-libraries-license.txt");
}
