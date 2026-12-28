use super::*;
use velora_core::config::Config;

/// The programs of a test run from another folder.
fn has_ffmpeg() -> bool {
    encoder::program().is_some()
}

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

/// Records a corner of the screen for two seconds, with a pause in the middle, and deletes it.
#[test]
#[ignore = "records the screen"]
fn a_recording_is_a_video_without_its_pauses() {
    assert!(has_ffmpeg());
    for (name, slow, sound) in [("fast", false, true), ("slow", true, false)] {
        if slow {
            unsafe { std::env::set_var("VELORA_SLOW_CAPTURE", "1") };
        }
        let plan = plan(name, |o| o.sound = sound);
        let file = plan.file.clone();
        let recorder = Recorder::start(plan, || {});
        let start = Instant::now();
        while recorder.seconds() < 1.0 {
            assert!(start.elapsed() < Duration::from_secs(10), "it does not start");
            std::thread::sleep(Duration::from_millis(5));
        }
        recorder.pause(true);
        std::thread::sleep(Duration::from_millis(700));
        assert!((1.0..1.1).contains(&recorder.seconds()));
        recorder.pause(false);
        std::thread::sleep(Duration::from_millis(1000));
        let length = recorder.finish().unwrap();
        assert!((1.95..2.3).contains(&length), "{name}: {length}");
        let bytes = std::fs::read(&file).unwrap();
        assert_eq!(&bytes[4..8], b"ftyp");
        // Compressed again, it is another one and lasts the same.
        let small = file.with_extension("small.mp4");
        let how = encoder::compress(encoder::Codec::H264, Engine::Processor, 33, (640, 360), 30, false);
        let mut steps = Vec::new();
        encoder::again(&file, &small, &how, length, |at| {
            steps.push(at);
            true
        })
        .unwrap();
        assert!(steps.last().is_some_and(|s| *s > 0.9), "{steps:?}");
        assert!(std::fs::metadata(&small).unwrap().len() > 1000);
        // One that is not wanted any more leaves nothing.
        let other = file.with_extension("other.mp4");
        assert_eq!(encoder::again(&file, &other, &how, length, |_| false), Err(String::new()));
        assert!(!other.exists());
        std::fs::remove_file(file).unwrap();
        std::fs::remove_file(small).unwrap();
    }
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
