//! A plain process ends with everything it started.
#![allow(clippy::std_instead_of_core, clippy::std_instead_of_alloc)]

use std::ffi::{OsStr, OsString};
use std::io::Read;
use std::time::{Duration, Instant};

use coqui_acp_harness::{Launch, PlainSpawn, Spawn};

/// The shell's child inherits its output, so killing the shell alone would
/// leave the output open, and the reader waiting, until the child exits.
#[test]
fn a_killed_process_ends_with_everything_it_started() {
    let launch = if cfg!(windows) {
        Launch::new("cmd.exe").args(["/d", "/c", "ping -n 30 127.0.0.1 >nul & echo done"])
    } else {
        Launch::new("/bin/sh").args(["-c", "sleep 30; echo done"])
    };
    let spawned = PlainSpawn.spawn(&launch).unwrap();
    let mut stdout = spawned.stdout;
    let (sender, received) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut output = String::new();
        let _ = stdout.read_to_string(&mut output);
        let _ = sender.send(output);
    });
    std::thread::sleep(Duration::from_secs(1));
    assert_eq!(spawned.process.try_wait().unwrap(), None, "it runs");
    let started = Instant::now();
    spawned.process.kill().unwrap();
    let output = received
        .recv_timeout(Duration::from_secs(15))
        .expect("the child outlived the kill and held the output open");
    assert!(started.elapsed() < Duration::from_secs(15));
    assert!(!output.contains("done"), "{output}");
    assert!(
        spawned.process.kill().is_ok(),
        "killing an ended process is no error"
    );
}

#[test]
fn an_exit_is_told_with_its_code() {
    let launch = if cfg!(windows) {
        Launch::new("cmd.exe").args(["/d", "/c", "exit 3"])
    } else {
        Launch::new("/bin/sh").args(["-c", "exit 3"])
    };
    let spawned = PlainSpawn.spawn(&launch).unwrap();
    let until = Instant::now() + Duration::from_secs(15);
    let exit = loop {
        if let Some(exit) = spawned.process.try_wait().unwrap() {
            break exit;
        }
        assert!(Instant::now() < until, "it never exited");
        std::thread::sleep(Duration::from_millis(20));
    };
    assert_eq!(exit.code, Some(3));
    assert_eq!(exit.to_string(), "exited with code 3");
    spawned.process.kill().unwrap();
}

#[test]
fn a_launchs_debug_never_shows_an_environment_value() {
    let launch = Launch::new("claude").env("ANTHROPIC_API_KEY", "sk-secret");
    let shown = format!("{launch:?}");
    assert!(
        shown.contains("ANTHROPIC_API_KEY") && !shown.contains("sk-secret"),
        "{shown}"
    );
}

#[test]
fn a_killed_process_reports_its_end_and_a_second_kill_does_nothing() {
    let launch = if cfg!(windows) {
        Launch::new("cmd.exe").args(["/d", "/c", "ping -n 30 127.0.0.1 >nul"])
    } else {
        Launch::new("/bin/sh").args(["-c", "sleep 30"])
    };
    let spawned = PlainSpawn.spawn(&launch).unwrap();
    spawned.process.kill().unwrap();
    assert!(
        spawned.process.try_wait().unwrap().is_some(),
        "a collected process has ended"
    );
    spawned.process.kill().unwrap();
}

#[test]
fn a_process_dropped_without_a_kill_ends_with_everything_it_started() {
    let launch = if cfg!(windows) {
        Launch::new("cmd.exe").args(["/d", "/c", "ping -n 30 127.0.0.1 >nul & echo done"])
    } else {
        Launch::new("/bin/sh").args(["-c", "sleep 30; echo done"])
    };
    let spawned = PlainSpawn.spawn(&launch).unwrap();
    let mut stdout = spawned.stdout;
    let (sender, received) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut output = String::new();
        let _ = stdout.read_to_string(&mut output);
        let _ = sender.send(output);
    });
    drop(spawned.process);
    drop(spawned.stdin);
    let output = received
        .recv_timeout(Duration::from_secs(15))
        .expect("the process outlived its handle");
    assert!(!output.contains("done"), "{output}");
}

#[test]
fn any_wait_for_an_exit_is_taken() {
    struct Silent;
    impl coqui_acp_harness::Process for Silent {
        fn kill(&self) -> std::io::Result<()> {
            Ok(())
        }
        fn try_wait(&self) -> std::io::Result<Option<coqui_acp_harness::Exit>> {
            Err(std::io::Error::other("no status"))
        }
    }
    assert_eq!(
        coqui_acp_harness::exit_text(&Silent, std::time::Duration::MAX),
        "closed its output"
    );
}

struct Stuck(std::sync::mpsc::Receiver<()>);

impl std::io::Write for Stuck {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        let _ = self.0.recv();
        Err(std::io::Error::other(format!(
            "{} bytes refused",
            bytes.len()
        )))
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[test]
fn a_write_never_waits_for_a_harness_that_has_stopped_reading() {
    let (release, stuck) = std::sync::mpsc::channel();
    let writer = coqui_acp_harness::line_writer(Box::new(Stuck(stuck)), 2, "test").unwrap();
    let started = std::time::Instant::now();
    let results: Vec<bool> = (0..5)
        .map(|number| writer(&serde_json::json!({"n": number})).is_ok())
        .collect();
    assert!(
        started.elapsed() < std::time::Duration::from_secs(2),
        "{:?}",
        started.elapsed()
    );
    assert!(results[0], "{results:?}");
    assert!(!results[4], "past the bound it is refused: {results:?}");
    drop(release);
    let until = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while writer(&serde_json::json!({})).is_ok() {
        assert!(std::time::Instant::now() < until, "a broken pipe is told");
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

#[test]
fn lines_are_written_whole_and_in_order() {
    #[derive(Clone, Default)]
    struct Kept(std::sync::Arc<std::sync::Mutex<Vec<u8>>>);
    impl std::io::Write for Kept {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(bytes);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let kept = Kept::default();
    let writer = coqui_acp_harness::line_writer(Box::new(kept.clone()), 64, "test").unwrap();
    for number in 0..32 {
        writer(&serde_json::json!({"n": number})).unwrap();
    }
    let until = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while kept
        .0
        .lock()
        .unwrap()
        .iter()
        .filter(|byte| **byte == b'\n')
        .count()
        < 32
    {
        assert!(std::time::Instant::now() < until);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let text = String::from_utf8(kept.0.lock().unwrap().clone()).unwrap();
    for (number, line) in text.lines().enumerate() {
        assert_eq!(line, format!("{{\"n\":{number}}}"));
    }
}

struct Exits(
    std::sync::atomic::AtomicUsize,
    std::sync::atomic::AtomicUsize,
);

impl coqui_acp_harness::Process for Exits {
    fn kill(&self) -> std::io::Result<()> {
        self.1.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Ok(())
    }

    fn try_wait(&self) -> std::io::Result<Option<coqui_acp_harness::Exit>> {
        if self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst) < 2 {
            Ok(None)
        } else {
            Err(std::io::Error::other("its status cannot be read"))
        }
    }
}

struct ExitsWith(
    std::sync::atomic::AtomicUsize,
    std::sync::atomic::AtomicUsize,
);

impl coqui_acp_harness::Process for ExitsWith {
    fn kill(&self) -> std::io::Result<()> {
        self.1.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Ok(())
    }

    fn try_wait(&self) -> std::io::Result<Option<coqui_acp_harness::Exit>> {
        if self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst) < 2 {
            Ok(None)
        } else {
            // What a real exit reports, from a real process that has just ended.
            let plain = coqui_acp_harness::PlainSpawn;
            let spawned = coqui_acp_harness::Spawn::spawn(&plain, &quick()).unwrap();
            let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
            loop {
                if let Some(exit) = spawned.process.try_wait()? {
                    return Ok(Some(exit));
                }
                assert!(std::time::Instant::now() < until);
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        }
    }
}

fn quick() -> coqui_acp_harness::Launch {
    if cfg!(windows) {
        coqui_acp_harness::Launch::new("cmd").arg("/c").arg("exit")
    } else {
        coqui_acp_harness::Launch::new("sh").arg("-c").arg("exit 0")
    }
}

#[test]
fn an_exit_with_its_output_still_open_ends_the_session_once() {
    let process = std::sync::Arc::new(ExitsWith(
        std::sync::atomic::AtomicUsize::new(0),
        std::sync::atomic::AtomicUsize::new(0),
    ));
    let ended = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counting = std::sync::Arc::clone(&ended);
    let done = coqui_acp_harness::ending_once();
    coqui_acp_harness::watch_exit(
        std::sync::Arc::clone(&process) as std::sync::Arc<dyn coqui_acp_harness::Process>,
        std::time::Duration::from_millis(5),
        std::time::Duration::from_millis(50),
        std::sync::Arc::clone(&done),
        move || {
            counting.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        },
    )
    .unwrap();
    let until = std::time::Instant::now() + std::time::Duration::from_secs(15);
    while ended.load(std::sync::atomic::Ordering::SeqCst) == 0 {
        assert!(std::time::Instant::now() < until, "the end never came");
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(
        process.1.load(std::sync::atomic::Ordering::SeqCst) >= 1,
        "what is left of it is ended"
    );
    assert!(done.load(std::sync::atomic::Ordering::SeqCst));
}

#[test]
fn a_status_that_cannot_be_read_stops_the_watch_and_ends_nothing() {
    let process = std::sync::Arc::new(Exits(
        std::sync::atomic::AtomicUsize::new(0),
        std::sync::atomic::AtomicUsize::new(0),
    ));
    let done = coqui_acp_harness::ending_once();
    let ended = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let saying = std::sync::Arc::clone(&ended);
    coqui_acp_harness::watch_exit(
        std::sync::Arc::clone(&process) as std::sync::Arc<dyn coqui_acp_harness::Process>,
        std::time::Duration::from_millis(5),
        std::time::Duration::from_millis(5),
        done,
        move || saying.store(true, std::sync::atomic::Ordering::SeqCst),
    )
    .unwrap();
    std::thread::sleep(std::time::Duration::from_millis(200));
    assert!(!ended.load(std::sync::atomic::Ordering::SeqCst));
    assert_eq!(process.1.load(std::sync::atomic::Ordering::SeqCst), 0);
}

#[test]
fn a_launchs_debug_shows_no_argument_value() {
    let launch = coqui_acp_harness::Launch::new("codex").arg("--config=api_key=\"hunter2\"");
    let shown = format!("{launch:?}");
    assert!(!shown.contains("hunter2"), "{shown}");
    assert!(shown.contains("codex"), "{shown}");
}

/// A stream over pipes, for what it does with what a line comes to.
fn stream_of(
    process: std::sync::Arc<dyn coqui_acp_harness::Process>,
) -> (
    coqui_acp_harness::Stream,
    std::sync::mpsc::Receiver<coqui_acp_harness::Event>,
) {
    let (sender, events) = std::sync::mpsc::channel();
    let sink: coqui_acp_harness::stream::EventHook =
        std::sync::Arc::new(move |event| sender.send(event).is_ok());
    let stream = coqui_acp_harness::Stream::new(
        "Test",
        process,
        std::sync::Arc::new(std::sync::Mutex::new(coqui_acp_harness::lines::Tail::new(
            4, 64,
        ))),
        std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
        sink,
    );
    (stream, events)
}

struct Running;

impl coqui_acp_harness::Process for Running {
    fn kill(&self) -> std::io::Result<()> {
        Ok(())
    }

    fn try_wait(&self) -> std::io::Result<Option<coqui_acp_harness::Exit>> {
        Ok(None)
    }
}

#[test]
fn a_refusal_nobody_waits_for_is_told() {
    let (stream, events) = stream_of(std::sync::Arc::new(Running));
    let input: &[u8] = b"{\"a\":1}\n";
    stream
        .read(
            Box::new(input),
            "test-stdout",
            |_| {
                coqui_acp_harness::Step::new(
                    Vec::new(),
                    vec![("nobody".to_string(), Err("Refused it".to_string()))],
                )
            },
            Vec::new,
        )
        .unwrap();
    let told: Vec<_> = events.iter().collect();
    assert!(
        told.iter().any(|event| matches!(
            event,
            coqui_acp_harness::Event::Notice { title, .. } if title == "Refused it"
        )),
        "{told:?}"
    );
}

#[test]
fn a_line_the_host_refuses_ends_the_harness_before_anything_reads_it() {
    let (mut stream, events) = stream_of(std::sync::Arc::new(Running));
    stream.on_line = Some(std::sync::Arc::new(|line| line["a"] != 2));
    let input: &[u8] = b"{\"a\":1}\n{\"a\":2}\n{\"a\":3}\n";
    let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let seeing = std::sync::Arc::clone(&seen);
    stream
        .read(
            Box::new(input),
            "test-stdout",
            move |line| {
                seeing.lock().unwrap().push(line["a"].clone());
                coqui_acp_harness::Step::default()
            },
            Vec::new,
        )
        .unwrap();
    let told: Vec<_> = events.iter().collect();
    assert_eq!(*seen.lock().unwrap(), [serde_json::json!(1)]);
    assert!(
        matches!(told.last(), Some(coqui_acp_harness::Event::Exited(why)) if why.contains("refused")),
        "{told:?}"
    );
}

struct Gone;

impl coqui_acp_harness::Process for Gone {
    fn kill(&self) -> std::io::Result<()> {
        Ok(())
    }

    fn try_wait(&self) -> std::io::Result<Option<coqui_acp_harness::Exit>> {
        let spawned = coqui_acp_harness::Spawn::spawn(&coqui_acp_harness::PlainSpawn, &quick())?;
        let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
        loop {
            if let Some(exit) = spawned.process.try_wait()? {
                return Ok(Some(exit));
            }
            assert!(std::time::Instant::now() < until);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }
}

/// A client slow to read holds the reader back: an exit meanwhile is told after what was already read.
#[test]
fn an_exit_is_told_after_everything_read_however_slow_the_sink() {
    use std::io::Write;

    let (reader, mut writer) = std::io::pipe().unwrap();
    for number in 0..5 {
        writeln!(writer, "{{\"n\":{number}}}").unwrap();
    }
    let (sender, events) = std::sync::mpsc::channel();
    let sink: coqui_acp_harness::stream::EventHook = std::sync::Arc::new(move |event| {
        std::thread::sleep(std::time::Duration::from_millis(150));
        sender.send(event).is_ok()
    });
    let mut stream = coqui_acp_harness::Stream::new(
        "Test",
        std::sync::Arc::new(Gone),
        std::sync::Arc::new(std::sync::Mutex::new(coqui_acp_harness::lines::Tail::new(
            4, 64,
        ))),
        std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
        sink,
    );
    stream.exit_poll = std::time::Duration::from_millis(5);
    // The quiet the reader must keep in the pipe before an exit is told is `exit_wait`: it has to outlast the longest
    // a loaded machine leaves the reader thread unscheduled between taking its place in the pipe and reading.
    stream.exit_wait = std::time::Duration::from_millis(500);
    stream
        .read(
            Box::new(reader),
            "test-stdout",
            |line| {
                coqui_acp_harness::Step::new(
                    vec![coqui_acp_harness::Event::Output(line["n"].to_string())],
                    Vec::new(),
                )
            },
            Vec::new,
        )
        .unwrap();
    let mut told = Vec::new();
    // The exit is what is waited for: `Gone` starts a program to learn it, which a loaded machine makes slow.
    while let Ok(event) = events.recv_timeout(std::time::Duration::from_secs(120)) {
        let over = matches!(event, coqui_acp_harness::Event::Exited(_));
        told.push(event);
        if over {
            break;
        }
    }
    drop(writer);
    let lines = told
        .iter()
        .filter(|event| matches!(event, coqui_acp_harness::Event::Output(_)))
        .count();
    assert_eq!(lines, 5, "{told:?}");
    assert!(
        matches!(told.last(), Some(coqui_acp_harness::Event::Exited(_))),
        "{told:?}"
    );
}

static REAL_FOLDER: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();

fn real_folder() -> Vec<std::path::PathBuf> {
    REAL_FOLDER.get().cloned().into_iter().collect()
}

/// A folder the environment of a launch puts first on `PATH` does not decide which program starts: the one this process finds
/// does, here in a folder the host named.
#[test]
fn a_bare_program_is_found_on_this_processs_path_and_not_on_one_the_launch_sets() {
    let root = std::env::temp_dir().join(format!("acp-own-path-{}", std::process::id()));
    let (real, impostor) = (root.join("real"), root.join("impostor"));
    for folder in [&real, &impostor] {
        std::fs::create_dir_all(folder).unwrap();
    }
    let name = "acp-own-path-agent";
    let file = if cfg!(windows) {
        format!("{name}.exe")
    } else {
        name.to_owned()
    };
    // The real program is a copy of this test program, which lists its tests and ends with status 0.
    std::fs::copy(std::env::current_exe().unwrap(), real.join(&file)).unwrap();
    // The impostor cannot start where Windows would look for it first (an empty program), and ends with 77 elsewhere.
    #[cfg(windows)]
    std::fs::write(impostor.join(&file), "").unwrap();
    #[cfg(unix)]
    {
        std::fs::write(impostor.join(&file), "#!/bin/sh\nexit 77\n").unwrap();
        std::fs::set_permissions(
            impostor.join(&file),
            std::os::unix::fs::PermissionsExt::from_mode(0o755),
        )
        .unwrap();
    }
    REAL_FOLDER.set(real.clone()).unwrap();
    coqui_acp_harness::set_program_dirs(real_folder);
    let launch = Launch::new(name)
        .arg("--list")
        .env("PATH", impostor.as_os_str());
    let spawned = PlainSpawn.spawn(&launch).unwrap();
    let mut stdout = spawned.stdout;
    let mut listed = String::new();
    let _ = stdout.read_to_string(&mut listed);
    let until = Instant::now() + Duration::from_secs(30);
    let exit = loop {
        if let Some(exit) = spawned.process.try_wait().unwrap() {
            break exit;
        }
        assert!(Instant::now() < until, "it never exited");
        std::thread::sleep(Duration::from_millis(20));
    };
    assert_eq!(exit.code, Some(0), "{listed}");
    assert!(listed.contains("a_bare_program_is_found"), "{listed}");
    // A name with a directory is started as it is, wherever the launch's path points.
    let direct = Launch::new(real.join(&file))
        .arg("--list")
        .env("PATH", impostor.as_os_str());
    let spawned = PlainSpawn.spawn(&direct).unwrap();
    let mut direct_out = spawned.stdout;
    let mut listed = String::new();
    let _ = direct_out.read_to_string(&mut listed);
    assert!(listed.contains("a_bare_program_is_found"), "{listed}");
    let _ = std::fs::remove_dir_all(&root);
}

/// What the host adds to a launch of this file's that asks for it, and to no other.
fn added(launch: &Launch) -> Vec<(OsString, Option<OsString>)> {
    if launch.env.contains_key(OsStr::new("ACP_ASKS_FOR_MORE")) {
        vec![
            ("ACP_GIVEN".into(), Some("by-the-host".into())),
            ("ACP_TAKEN".into(), None),
        ]
    } else {
        Vec::new()
    }
}

#[test]
fn a_process_starts_with_what_the_host_adds_to_its_launch() {
    coqui_acp_harness::set_launch_environment(added);
    let launch = if cfg!(windows) {
        Launch::new("cmd").args(["/d", "/c", "echo [%ACP_GIVEN%] [%ACP_TAKEN%]"])
    } else {
        Launch::new("sh").args(["-c", "echo \"[$ACP_GIVEN] [$ACP_TAKEN]\""])
    };
    let launch = launch.env("ACP_TAKEN", "the-launchs-own");
    let said = |launch: &Launch| {
        let spawned = PlainSpawn.spawn(launch).unwrap();
        let mut said = String::new();
        let mut stdout = spawned.stdout;
        stdout.read_to_string(&mut said).unwrap();
        said
    };
    let asked = said(&launch.clone().env("ACP_ASKS_FOR_MORE", "1"));
    assert!(asked.contains("[by-the-host]"), "{asked}");
    assert!(!asked.contains("the-launchs-own"), "{asked}");
    let plain = said(&launch);
    assert!(!plain.contains("by-the-host"), "{plain}");
    assert!(plain.contains("[the-launchs-own]"), "{plain}");
}

/// A program that ends the moment it starts is sometimes already gone when it would join its job, which the system refuses:
/// starting it must not fail, however loaded the machine is.
#[test]
fn a_program_that_ends_at_once_always_starts() {
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let burners: Vec<_> = (0..8)
        .map(|_| {
            let stop = std::sync::Arc::clone(&stop);
            std::thread::spawn(move || {
                let mut n = 0_u64;
                while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                    n = std::hint::black_box(n.wrapping_mul(31).wrapping_add(7));
                }
            })
        })
        .collect();
    let starters: Vec<_> = (0..4)
        .map(|_| {
            std::thread::spawn(|| {
                for _ in 0..500 {
                    let launch = if cfg!(windows) {
                        Launch::new("cmd.exe").args(["/d", "/c", "exit 0"])
                    } else {
                        Launch::new("/bin/sh").args(["-c", "exit 0"])
                    };
                    let spawned = PlainSpawn
                        .spawn(&launch)
                        .unwrap_or_else(|error| panic!("a quick program did not start: {error}"));
                    let _ = spawned.process.kill();
                }
            })
        })
        .collect();
    let failures = starters
        .into_iter()
        .filter_map(|starter| starter.join().err())
        .count();
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    for burner in burners {
        let _ = burner.join();
    }
    assert_eq!(failures, 0, "2000 starts");
}
