//! Port of telly's `internal/m3uplus` decoder (identical regex and quirks).

use std::collections::BTreeMap;
use std::sync::LazyLock;

use regex::Regex;

use crate::gourl::{Url, is_url};
use crate::panic::GoPanic;

#[derive(Clone, Debug, Default)]
pub struct Track {
    pub name: String,
    /// `#EXTINF` duration (parsed like Go, unused by telly itself).
    #[allow(dead_code)]
    pub length: f64,
    pub uri: Option<Url>,
    pub tags: BTreeMap<String, String>,
    pub raw: String,
    #[allow(dead_code)]
    pub line_number: usize,
}

static INFO_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"([^\s="]+)=(?:"(.*?)"|(\d+))(?:,([.*^,]))?|#EXTINF:(-?\d*\s*)|,(.*)"#)
        .expect("static regex")
});

#[derive(Debug)]
pub enum DecodeError {
    /// Regular error returned by `m3u.Decode`.
    Err(String),
    /// The Go implementation panics on this input.
    Panic(GoPanic),
}

/// `m3u.Decode`.
pub fn decode(data: &[u8]) -> Result<Vec<Track>, DecodeError> {
    let text = String::from_utf8_lossy(data);
    let mut tracks: Vec<Track> = Vec::new();
    let mut rest: &str = &text;
    let mut line_num = 0usize;
    loop {
        line_num += 1;
        let (line, eof) = match rest.find('\n') {
            Some(i) => {
                let l = &rest[..=i];
                rest = &rest[i + 1..];
                (l, false)
            }
            None => (rest, true),
        };
        if line_num == 1 && !crate::gofmt::trim_space(line).starts_with("#EXTM3U") {
            return Err(DecodeError::Err("malformed M3U provided".into()));
        }
        decode_line(&mut tracks, line, line_num)?;
        if eof {
            break;
        }
    }
    Ok(tracks)
}

fn decode_line(tracks: &mut Vec<Track>, line: &str, line_number: usize) -> Result<(), DecodeError> {
    let line = crate::gofmt::trim_space(line);
    if line.starts_with("#EXTINF:") {
        let (length, name, tags) = decode_info_line(line).map_err(DecodeError::Panic)?;
        tracks.push(Track {
            name,
            length,
            uri: None,
            tags,
            raw: line.to_string(),
            line_number,
        });
    } else if is_url(line) {
        let uri = Url::parse(line).ok();
        match tracks.last_mut() {
            Some(t) => t.uri = uri,
            None => {
                return Err(DecodeError::Panic(GoPanic::runtime(
                    "index out of range [-1]",
                )));
            }
        }
    }
    Ok(())
}

fn decode_info_line(line: &str) -> Result<(f64, String, BTreeMap<String, String>), GoPanic> {
    let matches: Vec<regex::Captures<'_>> = INFO_RE.captures_iter(line).collect();
    let g = |c: &regex::Captures<'_>, i: usize| c.get(i).map_or("", |m| m.as_str()).to_string();
    let mut duration = 0.0;
    let first = matches
        .first()
        .ok_or_else(|| GoPanic::runtime("index out of range [0] with length 0"))?;
    let dur_str = crate::gofmt::trim_space(&g(first, 5)).to_string();
    if dur_str != "-1" && !dur_str.is_empty() {
        duration = go_parse_float(&dur_str)
            .map_err(|e| GoPanic::value(format!("Duration parsing error: {e}")))?;
    }
    let title = g(matches.last().expect("non-empty"), 6);
    if matches.len() < 2 {
        return Err(GoPanic::runtime("slice bounds out of range [1:0]"));
    }
    let mut tags = BTreeMap::new();
    for m in &matches[1..matches.len() - 1] {
        let mut val = g(m, 2);
        if val.is_empty() {
            val = g(m, 3);
        }
        tags.insert(g(m, 1).to_lowercase(), val);
    }
    Ok((duration, title, tags))
}

/// `strconv.ParseFloat(s, 64)` for the inputs the regex can produce (`-?\d*`).
fn go_parse_float(s: &str) -> Result<f64, String> {
    s.parse::<f64>()
        .ok()
        .filter(|_| s.bytes().any(|b| b.is_ascii_digit()))
        .ok_or_else(|| {
            format!(
                "strconv.ParseFloat: parsing {}: invalid syntax",
                crate::gofmt::go_quote(s)
            )
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_tags_and_names() {
        let t = decode(b"#EXTM3U\n#EXTINF:-1 tvg-ID=\"a\" tvg-chno=\"7\",Name, x\nhttp://h/1.ts\n")
            .unwrap();
        assert_eq!(t.len(), 1);
        assert_eq!(t[0].name, "Name, x");
        assert_eq!(t[0].tags["tvg-id"], "a");
        assert_eq!(t[0].tags["tvg-chno"], "7");
        assert_eq!(t[0].uri.as_ref().unwrap().to_go_string(), "http://h/1.ts");
        assert_eq!(t[0].line_number, 2);
    }

    #[test]
    fn duration_and_errors() {
        let t = decode(b"#EXTM3U\n#EXTINF:120.5 a=\"b\",N\nudp://239.1.1.1:1\n").unwrap();
        assert_eq!(
            t[0].length, 120.0,
            "regex captures only the digits before the dot"
        );
        assert!(matches!(decode(b"x\n"), Err(DecodeError::Err(_))));
        assert!(matches!(decode(b""), Err(DecodeError::Err(_))));
        assert!(matches!(
            decode(b"#EXTM3U\nhttp://a/b\n"),
            Err(DecodeError::Panic(_))
        ));
        assert!(matches!(
            decode(b"#EXTM3U\n#EXTINF:-1\n"),
            Err(DecodeError::Panic(_))
        ));
    }
}
