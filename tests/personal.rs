use spotifast::{
    model::Page,
    personal::{Library, Request},
    settings::Settings,
};
use std::{
    fs, thread,
    time::{Duration, Instant},
};

#[track_caller]
fn wait(lib: &mut Library, ready: impl Fn(&Library) -> bool) {
    let ctx = egui::Context::default();
    let start = Instant::now();
    loop {
        lib.poll(&ctx);
        assert!(lib.error.is_none(), "{:?}", lib.error);
        if ready(lib) {
            break;
        }
        assert!(
            start.elapsed() < Duration::from_secs(if lib.scanning() { 120 } else { 10 }),
            "timeout at {} ms",
            lib.position
        );
        thread::sleep(Duration::from_millis(30));
    }
}
fn fixture(suffix: &str) -> (Library, std::path::PathBuf) {
    let root =
        std::env::temp_dir().join(format!("spotifast-library-{suffix}-{}", std::process::id()));
    let sub = root.join("album");
    fs::create_dir_all(&sub).unwrap();
    let mut wav = b"RIFF".to_vec();
    let size = 44100u32 * 2 * 4;
    wav.extend((36 + size).to_le_bytes());
    wav.extend(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
    wav.extend(44100u32.to_le_bytes());
    wav.extend(88200u32.to_le_bytes());
    wav.extend(b"\x02\0\x10\0data");
    wav.extend(size.to_le_bytes());
    wav.resize(wav.len() + size as usize, 0);
    fs::write(sub.join("Été.WAV"), &wav).unwrap();
    fs::write(root.join("Abc.wav"), &wav).unwrap();
    fs::write(root.join("bad.mp3"), b"invalid").unwrap();
    let mut lib = Library::default();
    lib.scan(&[root.display().to_string(), sub.display().to_string()]);
    wait(&mut lib, |l| !l.scanning());
    (lib, root)
}
#[test]
fn folders_filter_and_navigation() {
    let (mut lib, root) = fixture("scan");
    assert_eq!(lib.shown.len(), 2);
    assert_eq!(lib.shown[0].title, "Abc");
    assert_eq!(lib.shown[0].ms, 4000);
    lib.query = "été".into();
    lib.filter();
    assert_eq!(lib.shown.len(), 1);
    assert_eq!(
        Page::decode(&Page::LocalMusic.encode()),
        Some(Page::LocalMusic)
    );
    let settings: Settings = serde_json::from_str(r#"{"personal_folders":[]}"#).unwrap();
    assert!(settings.personal_folders.is_empty());
    fs::remove_dir_all(root).unwrap();
}
#[test]
#[ignore = "uses the system audio device with a silent WAV"]
fn local_transport() {
    let (mut lib, root) = fixture("transport");
    lib.tap = Some(spotifast::vis::AudioTap::new());
    lib.start(0, &Settings::default());
    wait(&mut lib, |l| l.position > 150);
    lib.send(Request::Toggle);
    wait(&mut lib, |l| l.paused);
    lib.send(Request::Seek(2000));
    wait(&mut lib, |l| l.position >= 1900);
    lib.send(Request::Toggle);
    wait(&mut lib, |l| l.position > 2200 && !l.paused);
    lib.send(Request::Step(1));
    wait(&mut lib, |l| {
        l.current.as_ref().is_some_and(|s| s.title == "Été")
    });
    lib.send(Request::Shuffle(true));
    wait(&mut lib, |l| {
        l.queue.first().is_some_and(|s| s.title == "Été")
    });
    lib.send(Request::Jump(1));
    wait(&mut lib, |l| {
        l.current.as_ref().is_some_and(|s| s.title != "Été")
    });
    lib.send(Request::Repeat(spotifast::player::RepeatMode::Context));
    lib.send(Request::Step(1));
    wait(&mut lib, |l| {
        l.current.as_ref().is_some_and(|s| s.title == "Été")
    });
    lib.stop();
    assert!(lib.current.is_none());
    thread::sleep(Duration::from_millis(300));
    fs::remove_dir_all(root).unwrap();
}
#[test]
#[ignore = "reads the user's own configured Downloads folder"]
fn defaults_scan() {
    let mut lib = Library::default();
    lib.scan(&Settings::default().personal_folders);
    wait(&mut lib, |l| !l.scanning());
    println!(
        "{} playable files, {} unavailable folders",
        lib.shown.len(),
        lib.errors
    );
    assert!(!lib.shown.is_empty());
    for ext in ["mp3", "m4a", "wav"] {
        let song = lib.shown.iter().find(|s| {
            s.path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case(ext))
        });
        if let Some(s) = song {
            let file = fs::File::open(&s.path).unwrap();
            let samples = rodio::Decoder::try_from(file).unwrap().take(44100).count();
            println!("{ext}: {samples} samples");
            assert!(samples > 0);
        }
    }
}
