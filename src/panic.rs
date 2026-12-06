//! Representation of the places where the Go implementation panics. At start-up
//! such a panic terminates the process (exit status 2); inside an HTTP handler
//! gin's Recovery middleware turns it into an empty 500 response.

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GoPanic {
    /// Text Go prints after `panic: `.
    pub what: String,
    /// True when a logrus `Panic*` entry was already written for it.
    pub logged: bool,
}

impl GoPanic {
    pub fn runtime(msg: &str) -> Self {
        GoPanic {
            what: format!("runtime error: {msg}"),
            logged: false,
        }
    }

    pub fn nil_deref() -> Self {
        GoPanic::runtime("invalid memory address or nil pointer dereference")
    }

    pub fn value(msg: String) -> Self {
        GoPanic {
            what: msg,
            logged: false,
        }
    }

    /// `log.Panic*`: writes the entry at level "panic" and panics with it.
    pub fn logrus(msg: &str, fields: &[(&str, String)]) -> Self {
        crate::logrus::log(crate::logrus::Level::Panic, msg, fields);
        GoPanic {
            what: "(*logrus.Entry) 0xc000010000".into(),
            logged: true,
        }
    }

    /// Terminates the process like an unrecovered Go panic.
    pub fn crash(&self) -> ! {
        crate::logrus::go_crash(&self.what)
    }
}
