//! Command line handling equivalent to spf13/pflag v1.0.3 with telly's flag set
//! (`ExitOnError`, deprecated flags hidden from usage).

use std::collections::HashMap;
use std::io::Write;

use crate::gofmt::{go_parse_bool, go_parse_int_base0, go_quote};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Str,
    Int,
    Bool,
}

pub struct FlagDef {
    pub name: &'static str,
    pub short: Option<char>,
    pub kind: Kind,
    pub default: &'static str,
    pub deprecated: bool,
}

pub const FLAGS: &[FlagDef] = &[
    FlagDef {
        name: "discovery.device-id",
        short: None,
        kind: Kind::Str,
        default: "12345678",
        deprecated: true,
    },
    FlagDef {
        name: "discovery.device-friendly-name",
        short: None,
        kind: Kind::Str,
        default: "telly",
        deprecated: true,
    },
    FlagDef {
        name: "discovery.device-auth",
        short: None,
        kind: Kind::Str,
        default: "telly123",
        deprecated: true,
    },
    FlagDef {
        name: "discovery.device-manufacturer",
        short: None,
        kind: Kind::Str,
        default: "Silicondust",
        deprecated: true,
    },
    FlagDef {
        name: "discovery.device-model-number",
        short: None,
        kind: Kind::Str,
        default: "HDTC-2US",
        deprecated: true,
    },
    FlagDef {
        name: "discovery.device-firmware-name",
        short: None,
        kind: Kind::Str,
        default: "hdhomeruntc_atsc",
        deprecated: true,
    },
    FlagDef {
        name: "discovery.device-firmware-version",
        short: None,
        kind: Kind::Str,
        default: "20150826",
        deprecated: true,
    },
    FlagDef {
        name: "discovery.ssdp",
        short: None,
        kind: Kind::Bool,
        default: "true",
        deprecated: true,
    },
    FlagDef {
        name: "filter.regex-inclusive",
        short: None,
        kind: Kind::Bool,
        default: "false",
        deprecated: true,
    },
    FlagDef {
        name: "filter.regex",
        short: None,
        kind: Kind::Str,
        default: ".*",
        deprecated: true,
    },
    FlagDef {
        name: "web.listen-address",
        short: Some('l'),
        kind: Kind::Str,
        default: "localhost:6077",
        deprecated: false,
    },
    FlagDef {
        name: "web.base-address",
        short: Some('b'),
        kind: Kind::Str,
        default: "localhost:6077",
        deprecated: false,
    },
    FlagDef {
        name: "log.level",
        short: None,
        kind: Kind::Str,
        default: "info",
        deprecated: false,
    },
    FlagDef {
        name: "log.requests",
        short: None,
        kind: Kind::Bool,
        default: "false",
        deprecated: false,
    },
    FlagDef {
        name: "iptv.playlist",
        short: None,
        kind: Kind::Str,
        default: "",
        deprecated: true,
    },
    FlagDef {
        name: "iptv.streams",
        short: None,
        kind: Kind::Int,
        default: "1",
        deprecated: true,
    },
    FlagDef {
        name: "iptv.starting-channel",
        short: None,
        kind: Kind::Int,
        default: "10000",
        deprecated: true,
    },
    FlagDef {
        name: "iptv.xmltv-channels",
        short: None,
        kind: Kind::Bool,
        default: "true",
        deprecated: true,
    },
    FlagDef {
        name: "config.file",
        short: Some('c'),
        kind: Kind::Str,
        default: "",
        deprecated: false,
    },
    FlagDef {
        name: "version",
        short: None,
        kind: Kind::Bool,
        default: "false",
        deprecated: false,
    },
];

const USAGE: &str = include_str!("usage.txt");

#[derive(Default, Debug)]
pub struct Parsed {
    /// Flags given on the command line (canonical value string).
    pub changed: HashMap<&'static str, String>,
    pub args: Vec<String>,
}

pub fn lookup(name: &str) -> Option<&'static FlagDef> {
    FLAGS.iter().find(|f| f.name == name)
}

fn usage(prog: &str) {
    let _ = write!(std::io::stderr(), "Usage of {prog}:\n{USAGE}");
}

fn fail(prog: &str, msg: String) -> ! {
    let _ = writeln!(std::io::stderr(), "{msg}");
    usage(prog);
    println!("{msg}");
    std::process::exit(2)
}

fn canonical(def: &FlagDef, value: &str) -> Result<String, String> {
    match def.kind {
        Kind::Str => Ok(value.to_string()),
        Kind::Bool => go_parse_bool(value).map(|b| b.to_string()).ok_or_else(|| {
            format!(
                "strconv.ParseBool: parsing {}: invalid syntax",
                go_quote(value)
            )
        }),
        Kind::Int => go_parse_int_base0(value)
            .map(|i| i.to_string())
            .ok_or_else(|| {
                let digits = value.trim_start_matches(['+', '-']);
                if !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) {
                    format!(
                        "strconv.ParseInt: parsing {}: value out of range",
                        go_quote(value)
                    )
                } else {
                    format!(
                        "strconv.ParseInt: parsing {}: invalid syntax",
                        go_quote(value)
                    )
                }
            }),
    }
}

fn set(p: &mut Parsed, prog: &str, def: &'static FlagDef, flag_name: &str, value: &str) {
    match canonical(def, value) {
        Ok(v) => {
            p.changed.insert(def.name, v);
            if def.deprecated {
                let _ = writeln!(
                    std::io::stderr(),
                    "Flag --{} has been deprecated, use the configuration file instead.",
                    def.name
                );
            }
        }
        Err(e) => fail(
            prog,
            format!(
                "invalid argument {} for {} flag: {e}",
                go_quote(value),
                go_quote(flag_name)
            ),
        ),
    }
}

fn help(prog: &str) -> ! {
    usage(prog);
    println!("pflag: help requested");
    std::process::exit(2)
}

pub fn parse(argv: &[String]) -> Parsed {
    let prog = argv
        .first()
        .map(String::as_str)
        .unwrap_or("telly")
        .to_string();
    let mut p = Parsed::default();
    let mut rest: Vec<String> = argv.iter().skip(1).cloned().collect();
    rest.reverse();
    while let Some(s) = rest.pop() {
        if s.len() < 2 || !s.starts_with('-') {
            p.args.push(s);
            continue;
        }
        if s == "--" {
            while let Some(a) = rest.pop() {
                p.args.push(a);
            }
            break;
        }
        if let Some(long) = s.strip_prefix("--") {
            if long.is_empty() || long.starts_with('-') || long.starts_with('=') {
                fail(&prog, format!("bad flag syntax: {s}"));
            }
            let (name, inline) = match long.split_once('=') {
                Some((n, v)) => (n, Some(v.to_string())),
                None => (long, None),
            };
            let Some(def) = lookup(name) else {
                if name == "help" {
                    help(&prog);
                }
                fail(&prog, format!("unknown flag: --{name}"));
            };
            let value = match (inline, def.kind) {
                (Some(v), _) => v,
                (None, Kind::Bool) => "true".to_string(),
                (None, _) => match rest.pop() {
                    Some(v) => v,
                    None => fail(&prog, format!("flag needs an argument: {s}")),
                },
            };
            set(&mut p, &prog, def, &format!("--{name}"), &value);
        } else {
            // shorthand cluster
            let chars: Vec<char> = s[1..].chars().collect();
            let mut i = 0;
            while i < chars.len() {
                let c = chars[i];
                let Some(def) = FLAGS.iter().find(|f| f.short == Some(c)) else {
                    if c == 'h' {
                        help(&prog);
                    }
                    fail(&prog, format!("unknown shorthand flag: '{c}' in {s}"));
                };
                let remaining: String = chars[i + 1..].iter().collect();
                let flag_name = format!("-{c}, --{}", def.name);
                if def.kind == Kind::Bool {
                    if let Some(v) = remaining.strip_prefix('=') {
                        set(&mut p, &prog, def, &flag_name, v);
                        break;
                    }
                    set(&mut p, &prog, def, &flag_name, "true");
                    i += 1;
                    continue;
                }
                let value = if let Some(v) = remaining.strip_prefix('=') {
                    v.to_string()
                } else if !remaining.is_empty() {
                    remaining
                } else if let Some(v) = rest.pop() {
                    v
                } else {
                    fail(&prog, format!("flag needs an argument: '{c}' in {s}"));
                };
                set(&mut p, &prog, def, &flag_name, &value);
                break;
            }
        }
    }
    p
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(a: &[&str]) -> Vec<String> {
        std::iter::once("telly")
            .chain(a.iter().copied())
            .map(String::from)
            .collect()
    }

    #[test]
    fn parses_long_short_and_values() {
        let p = parse(&v(&[
            "-c",
            "/x.toml",
            "--log.level=debug",
            "--version",
            "-lhost:1",
            "extra",
        ]));
        assert_eq!(p.changed["config.file"], "/x.toml");
        assert_eq!(p.changed["log.level"], "debug");
        assert_eq!(p.changed["version"], "true");
        assert_eq!(p.changed["web.listen-address"], "host:1");
        assert_eq!(p.args, vec!["extra"]);
    }

    #[test]
    fn int_flag_base0() {
        let p = parse(&v(&["--iptv.streams=0x10"]));
        assert_eq!(p.changed["iptv.streams"], "16");
    }
}
