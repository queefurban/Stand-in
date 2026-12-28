//! Logging: each line goes to the debugger channel (`OutputDebugStringA`, which debuggers and most
//! compatibility layers show) and, when it could be opened, to `viper.log` next to the game.

use alloc::string::String;
use alloc::vec::Vec;
use core::fmt::Write;

use core::sync::atomic::{AtomicU64, Ordering::Relaxed};

use crate::sys::{self, File, Mutex, WidePath};

/// Lines written so far, and the time they took: to the file, and to the debugger channel.
pub static LINES_N: AtomicU64 = AtomicU64::new(0);
pub static FILE_US: AtomicU64 = AtomicU64::new(0);
pub static DEBUG_US: AtomicU64 = AtomicU64::new(0);

struct Sink {
    file: Option<File>,
    t0: u64,
}

static SINK: Mutex<Sink> = Mutex::new(Sink { file: None, t0: 0 });

/// Starts the log. With a path, lines also go to that file (created fresh).
pub fn init(path: Option<&WidePath>) {
    let mut s = SINK.lock();
    s.t0 = sys::now_ms();
    s.file = path.and_then(File::create);
}

/// Whether lines are going to a file.
pub fn has_file() -> bool {
    SINK.lock().file.is_some()
}

/// Writes one line, prefixed with the time since [`init`].
pub fn write(msg: &str) {
    let t0 = sys::now_us();
    let mut s = SINK.lock();
    let t = sys::now_ms().saturating_sub(s.t0);
    let mut line = String::with_capacity(msg.len() + 16);
    let _ = write!(line, "[{:>6}.{:03}] {msg}\r\n", t / 1000, t % 1000);
    if let Some(f) = s.file.as_mut() {
        if !f.write(line.as_bytes()) {
            s.file = None;
        }
    }
    drop(s);
    let t1 = sys::now_us();
    let mut dbg: Vec<u8> = Vec::with_capacity(line.len() + 8);
    dbg.extend_from_slice(b"viper: ");
    dbg.extend(line.bytes().filter(|&b| b != 0));
    dbg.push(0);
    sys::debug_string(&dbg);
    LINES_N.fetch_add(1, Relaxed);
    FILE_US.fetch_add(t1.saturating_sub(t0), Relaxed);
    DEBUG_US.fetch_add(sys::now_us().saturating_sub(t1), Relaxed);
}

/// Writes one formatted line.
pub fn write_fmt(args: core::fmt::Arguments<'_>) {
    match args.as_str() {
        Some(s) => write(s),
        None => write(&alloc::fmt::format(args)),
    }
}

/// `format!`-style logging to `viper.log`.
#[macro_export]
macro_rules! log {
    ($($t:tt)*) => { $crate::log::write_fmt(::core::format_args!($($t)*)) };
}

/// Logs a panic without allocating (the heap may be what failed).
pub fn fatal(info: &core::panic::PanicInfo) {
    let mut buf = [0u8; 512];
    let mut w = FixedBuf { b: &mut buf, n: 0 };
    let _ = write!(w, "viper: FATAL: {info}\r\n");
    let n = w.n.min(buf.len() - 1);
    buf[n] = 0;
    sys::debug_string(&buf[..=n]);
    let mut s = SINK.lock();
    if let Some(f) = s.file.as_mut() {
        f.write(&buf[..n]);
        f.flush();
    }
}

struct FixedBuf<'a> {
    b: &'a mut [u8],
    n: usize,
}

impl Write for FixedBuf<'_> {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        let room = self.b.len().saturating_sub(self.n + 1);
        let k = s.len().min(room);
        self.b[self.n..self.n + k].copy_from_slice(&s.as_bytes()[..k]);
        self.n += k;
        Ok(())
    }
}
