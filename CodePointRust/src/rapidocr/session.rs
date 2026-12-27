//! One RapidOCR process per app. Only its pipes leave the cache during inference.
//! Never hold the cache lock while writing pixels or waiting for a result.
use super::*;
use std::{
    io::{BufRead, BufReader},
    process::{Child, ChildStdin, ChildStdout},
    sync::Mutex,
    time::{Duration, Instant},
};
use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};

#[derive(Clone, Copy, Debug, PartialEq)]
enum Mode {
    Release,
    Smart,
    Performance,
}

impl Mode {
    fn parse(value: &str) -> Self {
        match value {
            "release" => Self::Release,
            "performance" => Self::Performance,
            _ => Self::Smart,
        }
    }

    fn lifetime(self, repeated: bool) -> Duration {
        Duration::from_secs(match self {
            Self::Release => 0,
            Self::Smart if repeated => 15,
            Self::Smart => 5,
            Self::Performance => 30,
        })
    }
}

fn pressure(load: u32, free: u64) -> bool {
    load >= 90 || free <= 512 * 1024 * 1024
}

fn low_memory() -> bool {
    #[cfg(test)]
    if tests::SIMULATE_PRESSURE.load(std::sync::atomic::Ordering::Acquire) {
        return true;
    }
    let mut info: MEMORYSTATUSEX = unsafe { zeroed() };
    info.dwLength = size_of::<MEMORYSTATUSEX>() as u32;
    unsafe {
        GlobalMemoryStatusEx(&mut info) == 0 || pressure(info.dwMemoryLoad, info.ullAvailPhys)
    }
}

struct Cache {
    mode: Mode,
    worker: Option<Worker>,
    closed: bool,
}

static CACHE: Mutex<Cache> = Mutex::new(Cache {
    mode: Mode::Smart,
    worker: None,
    closed: false,
});
const TIMEOUT: Duration = Duration::from_secs(60);
const CHECK: Duration = Duration::from_millis(250);

struct Pipes {
    input: ChildStdin,
    output: BufReader<ChildStdout>,
}
struct Worker {
    child: Child,
    // Some while idle, None while the recognition thread owns the pipes.
    idle: Option<Pipes>,
    since: Instant,
    repeated: bool,
}

impl Worker {
    fn start() -> Result<Self, String> {
        #[cfg(not(test))]
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        #[cfg(test)]
        let exe = std::env::var_os("CODEPOINT_TEST_EXE").ok_or("missing CODEPOINT_TEST_EXE")?;
        let mut child = Command::new(exe)
            .args([ARG, "--reuse"])
            .env("PPOCR_BENCH_THREADS", "2")
            .env("PPOCR_USE_CLS", "0")
            .env("PPOCR_REC_FAST", "0")
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("无法启动 RapidOCR · {e}"))?;
        let pipes = Pipes {
            input: child.stdin.take().unwrap(),
            output: BufReader::new(child.stdout.take().unwrap()),
        };
        let pid = child.id();
        std::thread::spawn(move || monitor(pid));
        Ok(Self {
            child,
            idle: Some(pipes),
            since: Instant::now(),
            repeated: false,
        })
    }

    fn expired(&self, mode: Mode) -> bool {
        self.idle.is_some()
            && (self.since.elapsed() >= mode.lifetime(self.repeated) || low_memory())
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        // EOF releases the engine normally. Interrupt only an active native call
        // when the app shuts down or the watchdog has expired.
        if self.idle.take().is_none() {
            let _ = self.child.kill();
        }
    }
}

fn monitor(pid: u32) {
    loop {
        std::thread::sleep(CHECK);
        let mut cache = CACHE.lock().unwrap();
        let mode = cache.mode;
        let Some(w) = cache.worker.as_mut().filter(|w| w.child.id() == pid) else {
            break;
        };
        if w.idle.is_none() {
            if w.since.elapsed() >= TIMEOUT {
                // Keep the handle until the caller sees the pipe close.
                let _ = w.child.kill();
                break;
            }
        } else if w.expired(mode) || !matches!(w.child.try_wait(), Ok(None)) {
            cache.worker = None;
            break;
        }
    }
}

pub fn configure(settings: &crate::config::Settings) {
    let mode = if settings.text("ocr_engine") == "rapidocr" && settings.on("global_enabled") {
        Mode::parse(settings.text("ocr_memory_mode"))
    } else {
        Mode::Release
    };
    let mut cache = CACHE.lock().unwrap();
    cache.mode = mode;
    if cache.worker.as_ref().is_some_and(|w| w.expired(mode)) {
        cache.worker = None;
    }
}

pub fn shutdown() {
    let mut cache = CACHE.lock().unwrap();
    cache.closed = true;
    if let Some(mut worker) = cache.worker.take() {
        // The updater must be able to replace our executable immediately.
        let _ = worker.child.kill();
    }
}

fn acquire() -> Result<(Pipes, bool), String> {
    let mut cache = CACHE.lock().unwrap();
    if cache.closed {
        return Err("应用正在退出".into());
    }
    let mode = cache.mode;
    if let Some(w) = &mut cache.worker {
        if w.idle.is_none() {
            return Err("正在识别，请稍候。".into());
        }
        if w.expired(mode) || !matches!(w.child.try_wait(), Ok(None)) {
            cache.worker = None;
        }
    }
    let reused = cache.worker.is_some();
    if !reused {
        cache.worker = Some(Worker::start()?);
    }
    let worker = cache.worker.as_mut().unwrap();
    worker.since = Instant::now();
    worker.repeated = reused;
    Ok((worker.idle.take().unwrap(), reused))
}

pub fn recognize(image: Picture) -> Result<Ocr, String> {
    for attempt in 0..2 {
        let (mut pipes, reused) = acquire()?;
        let mut failed = false;
        // Count a long screenshot as a single request, even in release mode.
        let result = crate::screenshot::recognize_bands(image.clone(), |band| {
            if let Some(worker) = &mut CACHE.lock().unwrap().worker {
                worker.since = Instant::now();
            }
            let reply = pipes.exchange(&band);
            if reply.is_err() {
                failed = true;
            }
            decode(reply?, band.w, band.h)
        });
        let mut cache = CACHE.lock().unwrap();
        let mode = cache.mode;
        let Some(worker) = cache.worker.as_mut() else {
            return Err("应用正在退出".into());
        };
        let timed_out = failed && worker.since.elapsed() >= TIMEOUT;
        worker.since = Instant::now();
        worker.idle = Some(pipes);
        if failed || result.is_err() || worker.expired(mode) {
            cache.worker = None;
        }
        if timed_out {
            return Err("RapidOCR 识别超时，请缩小选区再试。".into());
        }
        // Retry a stale pipe once, never a timeout or an ordinary empty result.
        if !failed
            || !reused
            || attempt != 0
            || crate::OCR_CANCELLED.load(std::sync::atomic::Ordering::Acquire)
        {
            return result;
        }
    }
    unreachable!()
}

impl Pipes {
    fn exchange(&mut self, image: &Picture) -> Result<Reply, String> {
        let io = |e: std::io::Error| format!("RapidOCR 进程通信失败 · {e}");
        let (width, height) = write_frame(&mut self.input, image).map_err(io)?;
        let mut line = Vec::new();
        (&mut self.output)
            .take(8 * 1024 * 1024)
            .read_until(b'\n', &mut line)
            .map_err(io)?;
        if line.last() != Some(&b'\n') {
            return Err("RapidOCR 进程未返回完整结果".into());
        }
        let result = serde_json::from_slice(&line).map_err(|_| "RapidOCR 结果格式错误")?;
        Ok((result, width, height))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::windows::io::{AsHandle, AsRawHandle, OwnedHandle};
    use std::sync::atomic::{AtomicBool, Ordering};

    pub(super) static SIMULATE_PRESSURE: AtomicBool = AtomicBool::new(false);
    use windows_sys::Win32::{Foundation::WAIT_OBJECT_0, System::Threading::WaitForSingleObject};

    #[test]
    fn policy_uses_short_first_window_and_longer_bursts() {
        assert_eq!(Mode::parse("smart"), Mode::Smart);
        assert_eq!(Mode::parse("unknown"), Mode::Smart);
        assert_eq!(Mode::Smart.lifetime(false).as_secs(), 5);
        assert_eq!(Mode::Smart.lifetime(true).as_secs(), 15);
        for repeated in [true, false] {
            assert!(Mode::parse("release").lifetime(repeated).is_zero());
            assert_eq!(Mode::parse("performance").lifetime(repeated).as_secs(), 30);
        }
        assert!(pressure(90, 2 << 30));
        assert!(pressure(70, 512 << 20));
        assert!(!pressure(89, 2 << 30));
    }

    fn current() -> (u32, OwnedHandle) {
        let cache = CACHE.lock().unwrap();
        let worker = cache.worker.as_ref().expect("expected idle OCR process");
        assert!(worker.idle.is_some());
        (
            worker.child.id(),
            worker.child.as_handle().try_clone_to_owned().unwrap(),
        )
    }

    fn wait_exit(child: OwnedHandle, seconds: u32) {
        let start = Instant::now();
        let code = unsafe { WaitForSingleObject(child.as_raw_handle(), seconds * 1000 + 2500) };
        let elapsed = start.elapsed().as_secs_f64();
        println!("expected {seconds} s, process exited after {elapsed:.3} s");
        assert_eq!(code, WAIT_OBJECT_0);
        assert!(elapsed >= seconds as f64 - 0.2 && elapsed <= seconds as f64 + 1.5);
        assert!(CACHE.lock().unwrap().worker.is_none());
    }

    #[test]
    #[ignore = "Set CODEPOINT_TEST_EXE to the full executable and CODEPOINT_TEST_IMAGE to a PNG with text. Takes about one minute."]
    fn actual_worker_lifetime_and_recovery() {
        use crate::{clipboard::Entry, config::Settings};
        let mut settings =
            Settings::load(Some(std::env::temp_dir().join("cp-ocr-test-missing.json")));
        settings.set("ocr_engine", "rapidocr");
        settings.set("global_enabled", true);
        settings.set("ocr_memory_mode", "smart");
        configure(&settings);
        let path = std::env::var_os("CODEPOINT_TEST_IMAGE").unwrap();
        let image = Picture::from_entry(&Entry {
            format: 0,
            data: fs::read(path).unwrap().into(),
        })
        .unwrap();
        let once = || {
            let t = Instant::now();
            let ocr = recognize(image.clone()).unwrap();
            println!("elapsed {:?} ms", t.elapsed().as_millis());
            assert!(!ocr.text.is_empty());
            ocr.text
        };
        assert!(CACHE.lock().unwrap().worker.is_none());
        let expected = once();
        wait_exit(current().1, 5);
        assert_eq!(once(), expected);
        let pid = current().0;
        // Start the next request late enough to detect a timer anchored to startup.
        std::thread::sleep(Duration::from_millis(1000));
        for _ in 0..5 {
            assert_eq!(once(), expected);
            assert_eq!(current().0, pid);
        }
        wait_exit(current().1, 15);
        settings.set("ocr_memory_mode", "performance");
        configure(&settings);
        assert_eq!(once(), expected);
        wait_exit(current().1, 30);
        assert_eq!(once(), expected);
        let old = current().1;
        settings.set("ocr_memory_mode", "release");
        configure(&settings);
        wait_exit(old, 0);
        assert_eq!(once(), expected);
        assert!(CACHE.lock().unwrap().worker.is_none());
        settings.set("ocr_memory_mode", "smart");
        configure(&settings);
        assert_eq!(once(), expected);
        let old = current().1;
        SIMULATE_PRESSURE.store(true, Ordering::Release);
        wait_exit(old, 0);
        SIMULATE_PRESSURE.store(false, Ordering::Release);
        assert_eq!(once(), expected);
        // Simulate an external worker crash and confirm the next request recovers.
        {
            let mut cache = CACHE.lock().unwrap();
            let child = &mut cache.worker.as_mut().unwrap().child;
            child.kill().unwrap();
            child.wait().unwrap();
        }
        assert_eq!(once(), expected);
        let old = current().1;
        settings.set("ocr_engine", "windows");
        configure(&settings);
        wait_exit(old, 0);
        settings.set("ocr_engine", "rapidocr");
        configure(&settings);
        assert_eq!(once(), expected);
        let old = current().1;
        shutdown();
        wait_exit(old, 0);
    }
}
