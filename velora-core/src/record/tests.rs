use super::*;
use crate::config::Config;

fn plan(name: &str, change: impl FnOnce(&mut RecordOptions)) -> Plan {
    let mut options = Config::default().record;
    options.sound = false;
    change(&mut options);
    let file = std::env::temp_dir().join(format!("velora-test-{}-{name}.mp4", std::process::id()));
    Plan { area: RECT { left: 0, top: 0, right: 641, bottom: 361 }, file, options, engine: Engine::Processor }
}

#[test]
fn a_plan_follows_the_options() {
    let p = plan("a", |o| (o.fps, o.size) = ("60".into(), "720".into()));
    assert_eq!((p.fps(), p.size()), (60, (640, 360)));
    assert!(p.is_live());
    assert_eq!(Plan { area: RECT { left: 0, top: 0, right: 3840, bottom: 2160 }, ..p.clone() }.size(), (1280, 720));
    assert!(p.draft().to_string_lossy().ends_with("-a.recording.mp4"));
}

/// Frames that arrive late are made up for, so that the video lasts what it has to.
#[test]
fn what_is_written_lasts_what_it_should() {
    let (send, orders) = sync_channel(8);
    let (free, spare) = std::sync::mpsc::channel();
    send.send(Order::Frame(vec![1, 2], 1)).unwrap();
    send.send(Order::Same(2)).unwrap();
    send.send(Order::Frame(vec![3, 4], 2)).unwrap();
    drop(send);
    let mut out = Vec::new();
    write(&mut out, orders, free, &Shared::default());
    assert_eq!(out, [1, 2, 1, 2, 1, 2, 3, 4, 3, 4]);
    assert_eq!(spare.iter().last(), Some(vec![1, 2]));
}

#[test]
#[ignore = "needs the graphics card"]
fn some_engine_works() {
    let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    for engine in [Engine::Processor, Engine::Nvidia, Engine::Amd, Engine::Windows] {
        for codec in [encoder::Codec::H264, encoder::Codec::H265] {
            let start = Instant::now();
            println!("{engine:?} {codec:?}: {} in {} ms", encoder::works(engine, codec), start.elapsed().as_millis());
        }
    }
}

#[test]
fn videos_have_even_sides() {
    let r = even(&RECT { left: 5, top: 7, right: 106, bottom: 58 });
    assert_eq!((width(&r), height(&r), r.left), (100, 50, 5));
    assert_eq!(width(&even(&RECT { left: 0, top: 0, right: 1, bottom: 9 })), 2);
    assert_eq!(reduced((3840, 2160), Some(1080)), (1920, 1080));
    // One that is taller than wide.
    assert_eq!(reduced((1080, 1920), Some(720)), (720, 1280));
    assert_eq!(reduced((1366, 768), Some(1080)), (1366, 768));
    assert_eq!(reduced((1366, 768), Some(720)), (1280, 720));
    assert_eq!(reduced((3441, 1441), None), (3441, 1441));
}

#[test]
fn frames_have_the_bytes_ffmpeg_expects() {
    assert_eq!(Layout::Nv12.bytes((1920, 1080)), 3_110_400);
    assert_eq!(Layout::Bgra.bytes((10, 4)), 160);
}

/// Frames of any origin make a video, with a pause in the middle that is not in it.
#[test]
fn frames_from_anywhere_are_a_video() {
    struct Grey(u8);
    impl Frames for Grey {
        fn layout(&self) -> Layout {
            Layout::Bgra
        }
        fn next(&mut self, frame: &mut Vec<u8>, _: f32) -> Result<bool, String> {
            self.0 = self.0.wrapping_add(5);
            *frame = vec![self.0; Layout::Bgra.bytes((640, 360))];
            Ok(true)
        }
    }
    let plan = plan("any", |_| {});
    let file = plan.file.clone();
    let recorder = Recorder::start(plan, |_| Ok(Box::new(Grey(0))), || {});
    let start = Instant::now();
    while recorder.seconds() < 0.4 {
        assert!(start.elapsed() < Duration::from_secs(10), "it does not start");
        std::thread::sleep(Duration::from_millis(5));
    }
    recorder.pause(true);
    std::thread::sleep(Duration::from_millis(300));
    recorder.pause(false);
    let length = recorder.finish().unwrap();
    assert!((0.4..0.65).contains(&length), "{length}");
    assert_eq!(&std::fs::read(&file).unwrap()[4..8], b"ftyp");
    std::fs::remove_file(file).unwrap();
}
