include!("../velora-core/build/component.rs");
include!("../velora-core/build/beside.rs");

fn main() {
    component("Capture");
    beside("ffmpeg", "velora-ffmpeg.exe");
    beside("ffmpeg", "velora-ffmpeg-license.txt");
}
