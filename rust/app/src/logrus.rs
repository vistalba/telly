//! Reproduction of the sirupsen/logrus TextFormatter output used by telly
//! (`FullTimestamp: true`, no colors, sorted fields, logfmt quoting).

use std::io::Write;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU8, Ordering};

use crate::gofmt::go_quote;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Level {
    Panic = 0,
    Fatal = 1,
    Error = 2,
    Warn = 3,
    Info = 4,
    Debug = 5,
    Trace = 6,
}

impl Level {
    pub fn as_str(self) -> &'static str {
        match self {
            Level::Panic => "panic",
            Level::Fatal => "fatal",
            Level::Error => "error",
            Level::Warn => "warning",
            Level::Info => "info",
            Level::Debug => "debug",
            Level::Trace => "trace",
        }
    }

    /// `logrus.ParseLevel`.
    pub fn parse(s: &str) -> Result<Level, String> {
        match s.to_lowercase().as_str() {
            "panic" => Ok(Level::Panic),
            "fatal" => Ok(Level::Fatal),
            "error" => Ok(Level::Error),
            "warn" | "warning" => Ok(Level::Warn),
            "info" => Ok(Level::Info),
            "debug" => Ok(Level::Debug),
            "trace" => Ok(Level::Trace),
            _ => Err(format!("not a valid logrus Level: {}", go_quote(s))),
        }
    }
}

static LEVEL: AtomicU8 = AtomicU8::new(Level::Debug as u8);
static OUT: Mutex<()> = Mutex::new(());

pub fn set_level(l: Level) {
    LEVEL.store(l as u8, Ordering::Relaxed);
}

pub fn level() -> Level {
    match LEVEL.load(Ordering::Relaxed) {
        0 => Level::Panic,
        1 => Level::Fatal,
        2 => Level::Error,
        3 => Level::Warn,
        4 => Level::Info,
        5 => Level::Debug,
        _ => Level::Trace,
    }
}

pub fn enabled(l: Level) -> bool {
    l <= level()
}

fn needs_quoting(s: &str) -> bool {
    !s.chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | '_' | '/' | '@' | '^' | '+'))
}

fn append_kv(b: &mut String, key: &str, value: &str) {
    if !b.is_empty() {
        b.push(' ');
    }
    b.push_str(key);
    b.push('=');
    if needs_quoting(value) {
        b.push_str(&go_quote(value));
    } else {
        b.push_str(value);
    }
}

/// Go `time.RFC3339` in the local zone (TZ honoured).
pub fn rfc3339_local() -> String {
    rfc3339(&jiff::ZonedDateTime::now())
}

pub fn rfc3339(t: &jiff::ZonedDateTime) -> String {
    let off = t.offset().seconds();
    let base = t.strftime("%Y-%m-%dT%H:%M:%S").to_string();
    if off == 0 {
        format!("{base}Z")
    } else {
        let sign = if off < 0 { '-' } else { '+' };
        let a = off.abs();
        format!("{base}{sign}{:02}:{:02}", a / 3600, (a % 3600) / 60)
    }
}

pub fn format_entry(l: Level, msg: &str, fields: &[(&str, String)]) -> String {
    let mut data: Vec<(String, &String)> = fields
        .iter()
        .map(|(k, v)| {
            let k = match *k {
                "time" | "msg" | "level" | "logrus_error" => format!("fields.{k}"),
                k => k.to_string(),
            };
            (k, v)
        })
        .collect();
    data.sort_by(|a, b| a.0.cmp(&b.0));
    let mut b = String::new();
    append_kv(&mut b, "time", &rfc3339_local());
    append_kv(&mut b, "level", l.as_str());
    if !msg.is_empty() {
        append_kv(&mut b, "msg", msg);
    }
    for (k, v) in data {
        append_kv(&mut b, &k, v);
    }
    b.push('\n');
    b
}

pub fn log(l: Level, msg: &str, fields: &[(&str, String)]) {
    if !enabled(l) {
        return;
    }
    let line = format_entry(l, msg, fields);
    let _g = OUT.lock().unwrap_or_else(|e| e.into_inner());
    let _ = std::io::stderr().write_all(line.as_bytes());
}

/// Mimics the Go runtime output of an unrecovered panic in `main`.
pub fn go_crash(what: &str) -> ! {
    let _g = OUT.lock().unwrap_or_else(|e| e.into_inner());
    let _ = std::io::stderr().write_all(
        format!("panic: {what}\n\ngoroutine 1 [running]:\nmain.main()\n\t[telly rust port: no Go stack trace]\n").as_bytes(),
    );
    std::process::exit(2)
}

#[macro_export]
macro_rules! log_info { ($($a:tt)*) => { $crate::logrus::log($crate::logrus::Level::Info, &format!($($a)*), &[]) } }
#[macro_export]
macro_rules! log_warn { ($($a:tt)*) => { $crate::logrus::log($crate::logrus::Level::Warn, &format!($($a)*), &[]) } }
#[macro_export]
macro_rules! log_error { ($($a:tt)*) => { $crate::logrus::log($crate::logrus::Level::Error, &format!($($a)*), &[]) } }
#[macro_export]
macro_rules! log_debug { ($($a:tt)*) => { if $crate::logrus::enabled($crate::logrus::Level::Debug) { $crate::logrus::log($crate::logrus::Level::Debug, &format!($($a)*), &[]) } } }

/// `log.WithError(err).<Level>ln(msg)`.
pub fn with_error(l: Level, msg: &str, err: &str) {
    log(l, msg, &[("error", err.to_string())]);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quoting_rules() {
        assert!(!needs_quoting("info"));
        assert!(!needs_quoting("1.234ms"));
        assert!(needs_quoting("12µs"));
        assert!(needs_quoting("a b"));
        assert!(!needs_quoting(""));
    }

    #[test]
    fn entry_layout() {
        let e = format_entry(
            Level::Error,
            "x y",
            &[("error", "open /x: no such file".into()), ("b", "1".into())],
        );
        let rest = e.split_once(' ').unwrap().1;
        assert_eq!(
            rest,
            "level=error msg=\"x y\" b=1 error=\"open /x: no such file\"\n"
        );
        let e = format_entry(Level::Info, "", &[("time", "t".into())]);
        assert!(e.ends_with("level=info fields.time=t\n"));
    }

    #[test]
    fn parse_levels() {
        assert_eq!(Level::parse("WARN"), Ok(Level::Warn));
        assert_eq!(
            Level::parse("x"),
            Err("not a valid logrus Level: \"x\"".into())
        );
    }
}
