//! Prometheus text exposition with the metric families telly exposes
//! (`telly/internal/go-gin-prometheus`, version collector, process collector).
//! Go runtime metrics (`go_*`) have no Rust equivalent and are not exported.

use std::collections::{BTreeMap, VecDeque};
use std::fmt::Write as _;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Go `strconv.FormatFloat(f, 'g', -1, 64)`.
pub fn go_fmt_g(f: f64) -> String {
    if f.is_nan() {
        return "NaN".into();
    }
    if f.is_infinite() {
        return if f > 0.0 {
            "+Inf".into()
        } else {
            "-Inf".into()
        };
    }
    if f == 0.0 {
        return if f.is_sign_negative() {
            "-0".into()
        } else {
            "0".into()
        };
    }
    let e = format!("{f:e}");
    let (mant, exp) = e.split_once('e').unwrap_or((&e, "0"));
    let exp: i32 = exp.parse().unwrap_or(0);
    if !(-4..6).contains(&exp) {
        let sign = if exp < 0 { '-' } else { '+' };
        return format!("{mant}e{sign}{:02}", exp.abs());
    }
    format!("{f}")
}

struct Summary {
    sum: f64,
    count: u64,
    window: VecDeque<(Instant, f64)>,
}

const MAX_AGE: Duration = Duration::from_secs(600);
const MAX_SAMPLES: usize = 50_000;

impl Summary {
    const fn new() -> Self {
        Summary {
            sum: 0.0,
            count: 0,
            window: VecDeque::new(),
        }
    }

    fn observe(&mut self, v: f64, now: Instant) {
        self.sum += v;
        self.count += 1;
        self.window.push_back((now, v));
        if self.window.len() > MAX_SAMPLES {
            self.window.pop_front();
        }
    }

    fn quantiles(&mut self, now: Instant) -> [f64; 3] {
        while self
            .window
            .front()
            .is_some_and(|(t, _)| now.duration_since(*t) > MAX_AGE)
        {
            self.window.pop_front();
        }
        let mut v: Vec<f64> = self.window.iter().map(|(_, x)| *x).collect();
        if v.is_empty() {
            return [f64::NAN; 3];
        }
        v.sort_by(f64::total_cmp);
        let q = |p: f64| v[((p * v.len() as f64).ceil() as usize).clamp(1, v.len()) - 1];
        [q(0.5), q(0.9), q(0.99)]
    }
}

struct State {
    requests: BTreeMap<[String; 5], u64>,
    dur: Summary,
    req_sz: Summary,
    res_sz: Summary,
    scrapes: BTreeMap<u16, u64>,
}

static STATE: Mutex<State> = Mutex::new(State {
    requests: BTreeMap::new(),
    dur: Summary::new(),
    req_sz: Summary::new(),
    res_sz: Summary::new(),
    scrapes: BTreeMap::new(),
});
static IN_FLIGHT: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(0);

pub struct Observation<'a> {
    pub status: u16,
    pub method: &'a str,
    pub handler: &'a str,
    pub host: &'a str,
    pub url: &'a str,
    pub elapsed: Duration,
    pub req_size: usize,
    pub res_size: i64,
}

pub fn observe(o: Observation<'_>) {
    let now = Instant::now();
    let mut s = STATE.lock().unwrap_or_else(|e| e.into_inner());
    s.dur.observe(o.elapsed.as_secs_f64(), now);
    *s.requests
        .entry([
            o.status.to_string(),
            o.handler.into(),
            o.host.into(),
            o.method.into(),
            o.url.into(),
        ])
        .or_insert(0) += 1;
    s.req_sz.observe(o.req_size as f64, now);
    s.res_sz.observe(o.res_size as f64, now);
}

fn esc(v: &str) -> String {
    v.replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n")
}

fn summary(out: &mut String, name: &str, help: &str, s: &mut Summary, now: Instant) {
    let _ = writeln!(out, "# HELP {name} {help}\n# TYPE {name} summary");
    let q = s.quantiles(now);
    for (p, v) in ["0.5", "0.9", "0.99"].iter().zip(q) {
        let _ = writeln!(out, "{name}{{quantile=\"{p}\"}} {}", go_fmt_g(v));
    }
    let _ = writeln!(
        out,
        "{name}_sum {}\n{name}_count {}",
        go_fmt_g(s.sum),
        go_fmt_g(s.count as f64)
    );
}

fn proc_stats() -> Option<(f64, f64, f64, f64, f64, f64)> {
    let stat = std::fs::read_to_string("/proc/self/stat").ok()?;
    let rest = stat.rsplit_once(')')?.1;
    let f: Vec<&str> = rest.split_whitespace().collect();
    let tck = 100.0;
    let utime: f64 = f.get(11)?.parse().ok()?;
    let stime: f64 = f.get(12)?.parse().ok()?;
    let start: f64 = f.get(19)?.parse().ok()?;
    let vsize: f64 = f.get(20)?.parse().ok()?;
    let rss: f64 = f.get(21)?.parse().ok()?;
    let boot = std::fs::read_to_string("/proc/stat")
        .ok()?
        .lines()
        .find_map(|l| {
            l.strip_prefix("btime ")
                .and_then(|v| v.trim().parse::<f64>().ok())
        })?;
    let fds = std::fs::read_dir("/proc/self/fd")
        .map(|d| d.count() as f64)
        .unwrap_or(0.0);
    let max_fds = std::fs::read_to_string("/proc/self/limits")
        .ok()
        .and_then(|l| {
            l.lines()
                .find(|x| x.starts_with("Max open files"))
                .and_then(|x| {
                    x.split_whitespace()
                        .nth(3)
                        .and_then(|v| v.parse::<f64>().ok())
                })
        })
        .unwrap_or(0.0);
    let _ = (vsize, max_fds);
    Some((
        (utime + stime) / tck,
        fds,
        max_fds,
        rss * 4096.0,
        boot + start / tck,
        vsize,
    ))
}

/// Body of `GET /metrics`.
pub fn render(build_info: (&str, &str, &str, &str)) -> String {
    IN_FLIGHT.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    let now = Instant::now();
    let mut out = String::new();
    let mut s = STATE.lock().unwrap_or_else(|e| e.into_inner());
    out.push_str("# HELP exposed_channels_total Number of exposed channels.\n# TYPE exposed_channels_total gauge\nexposed_channels_total 0\n");
    summary(
        &mut out,
        "http_request_duration_seconds",
        "The HTTP request latencies in seconds.",
        &mut s.dur,
        now,
    );
    summary(
        &mut out,
        "http_request_size_bytes",
        "The HTTP request sizes in bytes.",
        &mut s.req_sz,
        now,
    );
    out.push_str("# HELP http_requests_total How many HTTP requests processed, partitioned by status code and HTTP method.\n# TYPE http_requests_total counter\n");
    for (k, v) in &s.requests {
        let _ = writeln!(
            out,
            "http_requests_total{{code=\"{}\",handler=\"{}\",host=\"{}\",method=\"{}\",url=\"{}\"}} {}",
            esc(&k[0]),
            esc(&k[1]),
            esc(&k[2]),
            esc(&k[3]),
            esc(&k[4]),
            go_fmt_g(*v as f64)
        );
    }
    summary(
        &mut out,
        "http_response_size_bytes",
        "The HTTP response sizes in bytes.",
        &mut s.res_sz,
        now,
    );
    if let Some((cpu, fds, max_fds, rss, start, vsize)) = proc_stats() {
        let _ = write!(
            out,
            "# HELP process_cpu_seconds_total Total user and system CPU time spent in seconds.\n# TYPE process_cpu_seconds_total counter\nprocess_cpu_seconds_total {}\n\
# HELP process_max_fds Maximum number of open file descriptors.\n# TYPE process_max_fds gauge\nprocess_max_fds {}\n\
# HELP process_open_fds Number of open file descriptors.\n# TYPE process_open_fds gauge\nprocess_open_fds {}\n\
# HELP process_resident_memory_bytes Resident memory size in bytes.\n# TYPE process_resident_memory_bytes gauge\nprocess_resident_memory_bytes {}\n\
# HELP process_start_time_seconds Start time of the process since unix epoch in seconds.\n# TYPE process_start_time_seconds gauge\nprocess_start_time_seconds {}\n\
# HELP process_virtual_memory_bytes Virtual memory size in bytes.\n# TYPE process_virtual_memory_bytes gauge\nprocess_virtual_memory_bytes {}\n",
            go_fmt_g(cpu),
            go_fmt_g(max_fds),
            go_fmt_g(fds),
            go_fmt_g(rss),
            go_fmt_g(start),
            go_fmt_g(vsize)
        );
    }
    let _ = write!(
        out,
        "# HELP promhttp_metric_handler_requests_in_flight Current number of scrapes being served.\n# TYPE promhttp_metric_handler_requests_in_flight gauge\npromhttp_metric_handler_requests_in_flight {}\n",
        IN_FLIGHT.load(std::sync::atomic::Ordering::SeqCst)
    );
    out.push_str("# HELP promhttp_metric_handler_requests_total Total number of scrapes by HTTP status code.\n# TYPE promhttp_metric_handler_requests_total counter\n");
    for code in [200u16, 500, 503] {
        let _ = writeln!(
            out,
            "promhttp_metric_handler_requests_total{{code=\"{code}\"}} {}",
            go_fmt_g(s.scrapes.get(&code).copied().unwrap_or(0) as f64)
        );
    }
    let (branch, goversion, revision, version) = build_info;
    let _ = write!(
        out,
        "# HELP telly_build_info A metric with a constant '1' value labeled by version, revision, branch, and goversion from which telly was built.\n# TYPE telly_build_info gauge\ntelly_build_info{{branch=\"{}\",goversion=\"{}\",revision=\"{}\",version=\"{}\"}} 1\n",
        esc(branch),
        esc(goversion),
        esc(revision),
        esc(version)
    );
    *s.scrapes.entry(200).or_insert(0) += 1;
    IN_FLIGHT.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn go_float_format() {
        assert_eq!(go_fmt_g(2.9526e-05), "2.9526e-05");
        assert_eq!(go_fmt_g(0.018960254999999995), "0.018960254999999995");
        assert_eq!(go_fmt_g(47.0), "47");
        assert_eq!(go_fmt_g(128155.0), "128155");
        assert_eq!(go_fmt_g(1.7e21), "1.7e+21");
        assert_eq!(go_fmt_g(1e6), "1e+06");
        assert_eq!(go_fmt_g(1765000000.5), "1.7650000005e+09");
    }
}
