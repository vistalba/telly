//! Go `time.Parse`/`Time.Format` for the few fixed layouts XMLTV handling uses.

use crate::gofmt::go_quote;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GoTime {
    pub year: i32,
    pub month: u32,
    pub day: u32,
    pub hour: u32,
    pub min: u32,
    pub sec: u32,
    /// UTC offset in seconds.
    pub offset: i32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Elem {
    Year,
    Month,
    Day,
    Hour,
    Minute,
    Second,
    NumTz,
    Lit(&'static str),
}

impl Elem {
    fn layout_str(self) -> &'static str {
        match self {
            Elem::Year => "2006",
            Elem::Month => "01",
            Elem::Day => "02",
            Elem::Hour => "15",
            Elem::Minute => "04",
            Elem::Second => "05",
            Elem::NumTz => "-0700",
            Elem::Lit(s) => s,
        }
    }
}

pub const XMLTV_LAYOUT: &str = "20060102150405 -0700";
const XMLTV: &[Elem] = &[
    Elem::Year,
    Elem::Month,
    Elem::Day,
    Elem::Hour,
    Elem::Minute,
    Elem::Second,
    Elem::Lit(" "),
    Elem::NumTz,
];
const DATE: &[Elem] = &[Elem::Year, Elem::Month, Elem::Day];
const YEAR: &[Elem] = &[Elem::Year];

fn is_digit(s: &[u8], i: usize) -> bool {
    s.get(i).is_some_and(u8::is_ascii_digit)
}

/// Go `getnum`.
fn getnum(s: &[u8], fixed: bool) -> Option<(u32, usize)> {
    if !is_digit(s, 0) {
        return None;
    }
    if !is_digit(s, 1) {
        if fixed {
            return None;
        }
        return Some((u32::from(s[0] - b'0'), 1));
    }
    Some((u32::from(s[0] - b'0') * 10 + u32::from(s[1] - b'0'), 2))
}

fn days_in(month: u32, year: i32) -> u32 {
    match month {
        2 => {
            if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) {
                29
            } else {
                28
            }
        }
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// Go `atoi` used for zone offsets (optional leading '-').
fn small_atoi(s: &str) -> Option<i32> {
    let (neg, d) = match s.strip_prefix('-') {
        Some(d) => (true, d),
        None => (false, s),
    };
    if d.is_empty() || !d.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let v: i32 = d.parse().ok()?;
    Some(if neg { -v } else { v })
}

fn parse(layout_name: &str, elems: &[Elem], value: &str) -> Result<GoTime, String> {
    let bad = |le: Elem, rest: &str| {
        format!(
            "parsing time {} as {}: cannot parse {} as {}",
            go_quote(value),
            go_quote(layout_name),
            go_quote(rest),
            go_quote(le.layout_str())
        )
    };
    let range = |what: &str| format!("parsing time {}: {what} out of range", go_quote(value));
    let mut t = GoTime {
        year: 1,
        month: 1,
        day: 1,
        ..Default::default()
    };
    let mut rest = value;
    let mut range_err: Option<&str> = None;
    for &e in elems {
        let b = rest.as_bytes();
        match e {
            Elem::Lit(l) => {
                if !rest.starts_with(l) {
                    return Err(bad(e, rest));
                }
                rest = &rest[l.len()..];
            }
            Elem::Year => {
                if b.len() < 4 || !b[..4].iter().all(u8::is_ascii_digit) {
                    return Err(bad(e, rest));
                }
                t.year = rest[..4].parse().map_err(|_| bad(e, rest))?;
                rest = &rest[4..];
            }
            Elem::Month | Elem::Day | Elem::Minute | Elem::Second | Elem::Hour => {
                let (n, used) = getnum(b, e != Elem::Hour).ok_or_else(|| bad(e, rest))?;
                match e {
                    Elem::Month => {
                        if !(1..=12).contains(&n) {
                            range_err.get_or_insert("month");
                        }
                        t.month = n;
                    }
                    Elem::Day => t.day = n,
                    Elem::Hour => {
                        if n >= 24 {
                            range_err.get_or_insert("hour");
                        }
                        t.hour = n;
                    }
                    Elem::Minute => {
                        if n >= 60 {
                            range_err.get_or_insert("minute");
                        }
                        t.min = n;
                    }
                    _ => {
                        if n >= 60 {
                            range_err.get_or_insert("second");
                        }
                        t.sec = n;
                    }
                }
                rest = &rest[used..];
                if e == Elem::Second {
                    // Go accepts fractional seconds that the layout does not mention.
                    let rb = rest.as_bytes();
                    if rb.len() >= 2 && (rb[0] == b'.' || rb[0] == b',') && rb[1].is_ascii_digit() {
                        let mut i = 1;
                        while i < rb.len() && rb[i].is_ascii_digit() {
                            i += 1;
                        }
                        rest = &rest[i..];
                    }
                }
            }
            Elem::NumTz => {
                if b.len() < 5 || (b[0] != b'+' && b[0] != b'-') {
                    return Err(bad(e, rest));
                }
                let hh = small_atoi(&rest[1..3]).ok_or_else(|| bad(e, rest))?;
                let mm = small_atoi(&rest[3..5]).ok_or_else(|| bad(e, rest))?;
                let mut off = (hh * 60 + mm) * 60;
                if b[0] == b'-' {
                    off = -off;
                }
                t.offset = off;
                rest = &rest[5..];
            }
        }
        if let Some(r) = range_err {
            return Err(range(r));
        }
    }
    if !rest.is_empty() {
        return Err(format!(
            "parsing time {}: extra text: {rest}",
            go_quote(value)
        ));
    }
    if t.day < 1 || t.day > days_in(t.month, t.year) {
        return Err(format!(
            "parsing time {}: day out of range",
            go_quote(value)
        ));
    }
    Ok(t)
}

impl GoTime {
    /// Go's zero `time.Time` (0001-01-01 00:00:00 UTC).
    pub fn zero() -> GoTime {
        GoTime {
            year: 1,
            month: 1,
            day: 1,
            ..Default::default()
        }
    }

    pub fn parse_xmltv(v: &str) -> Result<GoTime, String> {
        parse(XMLTV_LAYOUT, XMLTV, v)
    }

    pub fn parse_date(v: &str) -> Result<GoTime, String> {
        parse("20060102", DATE, v)
    }

    pub fn parse_year(v: &str) -> Result<GoTime, String> {
        parse("2006", YEAR, v)
    }

    /// `time.Time.IsZero` for values produced by `parse_date`/`parse_year` (UTC).
    pub fn is_zero(&self) -> bool {
        self.year == 1
            && self.month == 1
            && self.day == 1
            && self.hour == 0
            && self.min == 0
            && self.sec == 0
            && self.offset == 0
    }

    pub fn format_xmltv(&self) -> String {
        let z = self.offset / 60;
        let (sign, z) = if z < 0 { ('-', -z) } else { ('+', z) };
        format!(
            "{:04}{:02}{:02}{:02}{:02}{:02} {sign}{:02}{:02}",
            self.year,
            self.month,
            self.day,
            self.hour,
            self.min,
            self.sec,
            z / 60,
            z % 60
        )
    }

    pub fn format_date(&self) -> String {
        format!("{:04}{:02}{:02}", self.year, self.month, self.day)
    }

    /// `t.Format("2006-01-02 15:04:05")`.
    pub fn format_air_date(&self) -> String {
        format!(
            "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
            self.year, self.month, self.day, self.hour, self.min, self.sec
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xmltv_roundtrip() {
        let t = GoTime::parse_xmltv("20261206090000 -0230").unwrap();
        assert_eq!(t.format_xmltv(), "20261206090000 -0230");
        assert_eq!(
            GoTime::parse_xmltv("20261206090000 -0000")
                .unwrap()
                .format_xmltv(),
            "20261206090000 +0000"
        );
    }

    #[test]
    fn go_error_texts() {
        assert_eq!(
            GoTime::parse_xmltv("2026120609000 +0000").unwrap_err(),
            "parsing time \"2026120609000 +0000\" as \"20060102150405 -0700\": cannot parse \"0 +0000\" as \"05\""
        );
        assert_eq!(
            GoTime::parse_date("20261301").unwrap_err(),
            "parsing time \"20261301\": month out of range"
        );
        assert_eq!(
            GoTime::parse_date("20260230").unwrap_err(),
            "parsing time \"20260230\": day out of range"
        );
        assert_eq!(
            GoTime::parse_year("2019x").unwrap_err(),
            "parsing time \"2019x\": extra text: x"
        );
        assert!(GoTime::parse_year("19").is_err());
    }
}
