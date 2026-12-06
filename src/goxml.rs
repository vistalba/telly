//! Minimal XML reader and writer with the observable behaviour of Go's
//! `encoding/xml` as used by telly: a strict decoder (UTF-8 only, no
//! CharsetReader, the five predefined entities) and the `Marshal`/
//! `MarshalIndent` printer including its indentation quirks.

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Element {
    pub name: String,
    pub attrs: Vec<(String, String)>,
    pub children: Vec<Node>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Node {
    Elem(Element),
    Text(String),
}

impl Element {
    /// Concatenated character data directly inside this element (Go `string` target).
    pub fn text(&self) -> String {
        let mut s = String::new();
        for c in &self.children {
            if let Node::Text(t) = c {
                s.push_str(t);
            }
        }
        s
    }

    pub fn elems(&self) -> impl Iterator<Item = &Element> {
        self.children.iter().filter_map(|c| match c {
            Node::Elem(e) => Some(e),
            Node::Text(_) => None,
        })
    }

    /// Last attribute with the given local name (Go assigns every match, the last wins).
    pub fn attr(&self, name: &str) -> Option<&str> {
        self.attrs
            .iter()
            .rev()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }
}

fn local(name: &str) -> String {
    match name.find(':') {
        Some(i) if i >= 1 && i <= name.len().saturating_sub(2) => name[i + 1..].to_string(),
        _ => name.to_string(),
    }
}

fn is_in_char_range(c: char) -> bool {
    let r = c as u32;
    r == 0x09
        || r == 0x0A
        || r == 0x0D
        || (0x20..=0xD7FF).contains(&r)
        || (0xE000..=0xFFFD).contains(&r)
        || (0x10000..=0x10FFFF).contains(&r)
}

fn is_name_start(c: char) -> bool {
    c.is_alphabetic() || c == '_' || c == ':' || (c as u32) > 0x7f
}

fn is_name_char(c: char) -> bool {
    is_name_start(c) || c.is_ascii_digit() || c == '-' || c == '.' || c == '\u{b7}'
}

struct Reader<'a> {
    s: &'a str,
    pos: usize,
    line: usize,
}

type PResult<T> = Result<T, String>;

impl<'a> Reader<'a> {
    fn syntax(&self, msg: impl Into<String>) -> String {
        format!("XML syntax error on line {}: {}", self.line, msg.into())
    }

    fn peek(&self) -> Option<char> {
        self.s[self.pos..].chars().next()
    }

    fn next(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.pos += c.len_utf8();
        if c == '\n' {
            self.line += 1;
        }
        Some(c)
    }

    fn eof(&self) -> String {
        self.syntax("unexpected EOF")
    }

    fn starts(&self, p: &str) -> bool {
        self.s[self.pos..].starts_with(p)
    }

    fn advance(&mut self, n: usize) {
        for _ in 0..n {
            self.next();
        }
    }

    fn skip_space(&mut self) {
        while matches!(self.peek(), Some(' ' | '\t' | '\r' | '\n')) {
            self.next();
        }
    }

    fn name(&mut self) -> Option<String> {
        let start = self.pos;
        match self.peek() {
            Some(c) if is_name_start(c) => {
                self.next();
            }
            _ => return None,
        }
        while matches!(self.peek(), Some(c) if is_name_char(c)) {
            self.next();
        }
        Some(self.s[start..self.pos].to_string())
    }

    /// Reads text up to `stop` (exclusive), decoding entities.
    fn text_until(&mut self, stop: char, in_attr: bool) -> PResult<String> {
        let mut out = String::new();
        loop {
            let Some(c) = self.peek() else {
                return Err(self.eof());
            };
            if c == stop {
                return Ok(out);
            }
            if in_attr && c == '<' {
                return Err(self.syntax("unescaped < inside quoted string"));
            }
            self.next();
            if c == '&' {
                out.push_str(&self.entity()?);
                continue;
            }
            if c == '\r' {
                // Go normalises \r\n and lone \r to \n.
                if self.peek() == Some('\n') {
                    self.next();
                }
                out.push('\n');
                continue;
            }
            if !is_in_char_range(c) {
                return Err(self.syntax(format!("illegal character code U+{:04X}", c as u32)));
            }
            out.push(c);
        }
    }

    fn entity(&mut self) -> PResult<String> {
        let start = self.pos;
        if self.peek() == Some('#') {
            self.next();
            let hex = self.peek() == Some('x');
            if hex {
                self.next();
            }
            let ds = self.pos;
            while matches!(self.peek(), Some(c) if c.is_ascii_hexdigit()) {
                self.next();
            }
            let digits = &self.s[ds..self.pos];
            if self.peek() == Some(';') {
                self.next();
                let v = u32::from_str_radix(digits, if hex { 16 } else { 10 }).ok();
                if let Some(ch) = v.and_then(char::from_u32).filter(|c| is_in_char_range(*c)) {
                    return Ok(ch.to_string());
                }
            }
        } else if let Some(n) = self.name() {
            if self.peek() == Some(';') {
                self.next();
                match n.as_str() {
                    "lt" => return Ok("<".into()),
                    "gt" => return Ok(">".into()),
                    "amp" => return Ok("&".into()),
                    "apos" => return Ok("'".into()),
                    "quot" => return Ok("\"".into()),
                    _ => {}
                }
            }
        }
        let raw = &self.s[start..self.pos];
        Err(self.syntax(format!("invalid character entity &{raw}")))
    }

    fn skip_until(&mut self, end: &str) -> PResult<()> {
        while !self.starts(end) {
            if self.next().is_none() {
                return Err(self.eof());
            }
        }
        self.advance(end.chars().count());
        Ok(())
    }

    fn directive(&mut self) -> PResult<()> {
        // After "<!": skip balancing nested <...> and quoted strings.
        let mut depth = 0;
        let mut quote: Option<char> = None;
        loop {
            let Some(c) = self.next() else {
                return Err(self.eof());
            };
            if let Some(q) = quote {
                if c == q {
                    quote = None;
                }
                continue;
            }
            match c {
                '\'' | '"' => quote = Some(c),
                '<' => {
                    if self.starts("!--") {
                        self.advance(3);
                        self.skip_until("-->")?;
                    } else {
                        depth += 1;
                    }
                }
                '>' => {
                    if depth == 0 {
                        return Ok(());
                    }
                    depth -= 1;
                }
                _ => {}
            }
        }
    }

    fn proc_inst(&mut self) -> PResult<()> {
        // After "<?".
        let Some(target) = self.name() else {
            return Err(self.syntax("expected target name after <?"));
        };
        let start = self.pos;
        while !self.starts("?>") {
            if self.next().is_none() {
                return Err(self.eof());
            }
        }
        let content = self.s[start..self.pos].to_string();
        self.advance(2);
        if target == "xml" {
            if let Some(ver) = proc_param(&content, "version") {
                if ver != "1.0" {
                    return Err(format!(
                        "xml: unsupported version {}; only version 1.0 is supported",
                        crate::gofmt::go_quote(&ver)
                    ));
                }
            }
            if let Some(enc) = proc_param(&content, "encoding") {
                if !enc.is_empty() && !enc.eq_ignore_ascii_case("utf-8") {
                    return Err(format!(
                        "xml: encoding {} declared but Decoder.CharsetReader is nil",
                        crate::gofmt::go_quote(&enc)
                    ));
                }
            }
        }
        Ok(())
    }

    /// Parses the element whose '<' has already been consumed.
    fn element(&mut self) -> PResult<Element> {
        let Some(raw_name) = self.name() else {
            return Err(self.syntax("expected element name after <"));
        };
        let mut el = Element {
            name: local(&raw_name),
            ..Default::default()
        };
        loop {
            self.skip_space();
            match self.peek() {
                None => return Err(self.eof()),
                Some('/') => {
                    self.next();
                    if self.next() != Some('>') {
                        return Err(self.syntax("expected /> in element"));
                    }
                    return Ok(el);
                }
                Some('>') => {
                    self.next();
                    break;
                }
                _ => {
                    let Some(an) = self.name() else {
                        return Err(self.syntax("expected attribute name in element"));
                    };
                    self.skip_space();
                    if self.next() != Some('=') {
                        return Err(self.syntax("attribute name without = in element"));
                    }
                    self.skip_space();
                    let q = self.next();
                    if q != Some('"') && q != Some('\'') {
                        return Err(self.syntax("unquoted or missing attribute value in element"));
                    }
                    let v = self.text_until(q.unwrap_or('"'), true)?;
                    self.next();
                    el.attrs.push((local(&an), v));
                }
            }
        }
        // content
        loop {
            if self.pos >= self.s.len() {
                return Err(self.eof());
            }
            if self.starts("</") {
                self.advance(2);
                let n = self.name().unwrap_or_default();
                self.skip_space();
                if self.next() != Some('>') {
                    return Err(self.syntax(format!("invalid characters between </{n} and >")));
                }
                if n != raw_name {
                    return Err(self.syntax(format!("element <{raw_name}> closed by </{n}>")));
                }
                return Ok(el);
            } else if self.starts("<!--") {
                self.advance(4);
                self.skip_until("-->")?;
            } else if self.starts("<![CDATA[") {
                self.advance(9);
                let start = self.pos;
                while !self.starts("]]>") {
                    if self.next().is_none() {
                        return Err(self.eof());
                    }
                }
                let t = self.s[start..self.pos]
                    .replace("\r\n", "\n")
                    .replace('\r', "\n");
                self.advance(3);
                push_text(&mut el, t);
            } else if self.starts("<?") {
                self.advance(2);
                self.proc_inst()?;
            } else if self.starts("<!") {
                self.advance(2);
                self.directive()?;
            } else if self.starts("<") {
                self.next();
                let child = self.element()?;
                el.children.push(Node::Elem(child));
            } else {
                let t = self.text_until('<', false)?;
                push_text(&mut el, t);
            }
        }
    }
}

fn push_text(el: &mut Element, t: String) {
    if let Some(Node::Text(prev)) = el.children.last_mut() {
        prev.push_str(&t);
    } else {
        el.children.push(Node::Text(t));
    }
}

fn proc_param(content: &str, name: &str) -> Option<String> {
    let idx = content.find(name)?;
    let rest = content[idx + name.len()..].trim_start();
    let rest = rest.strip_prefix('=')?.trim_start();
    let q = rest.chars().next()?;
    if q != '"' && q != '\'' {
        return None;
    }
    let rest = &rest[1..];
    let end = rest.find(q)?;
    Some(rest[..end].to_string())
}

/// `xml.NewDecoder(r).Decode(&v)`: returns the first element of the document.
pub fn parse_document(data: &[u8]) -> Result<Element, String> {
    let s = match std::str::from_utf8(data) {
        Ok(s) => s,
        Err(e) => {
            let line = 1 + data[..e.valid_up_to()]
                .iter()
                .filter(|b| **b == b'\n')
                .count();
            // Go reports invalid UTF-8 only when the decoder reaches it; for
            // documents where it is inside the root element this is the same.
            return Err(format!("XML syntax error on line {line}: invalid UTF-8"));
        }
    };
    let mut r = Reader { s, pos: 0, line: 1 };
    loop {
        if r.pos >= s.len() {
            return Err("EOF".into());
        }
        if r.starts("<?") {
            r.advance(2);
            r.proc_inst()?;
        } else if r.starts("<!--") {
            r.advance(4);
            r.skip_until("-->")?;
        } else if r.starts("<![CDATA[") {
            r.advance(9);
            r.skip_until("]]>")?;
        } else if r.starts("<!") {
            r.advance(2);
            r.directive()?;
        } else if r.starts("</") {
            r.advance(2);
            let n = r.name().unwrap_or_default();
            return Err(r.syntax(format!("unexpected end element </{n}>")));
        } else if r.starts("<") {
            r.next();
            return r.element();
        } else {
            r.text_until('<', false).map_err(|e| {
                if e.ends_with("unexpected EOF") {
                    "EOF".to_string()
                } else {
                    e
                }
            })?;
        }
    }
}

/// Go `xml.EscapeText` / `printer.EscapeString`.
pub fn escape_into(out: &mut String, s: &str) {
    for c in s.chars() {
        match c {
            '"' => out.push_str("&#34;"),
            '\'' => out.push_str("&#39;"),
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '\t' => out.push_str("&#x9;"),
            '\n' => out.push_str("&#xA;"),
            '\r' => out.push_str("&#xD;"),
            c if !is_in_char_range(c) => out.push('\u{FFFD}'),
            c => out.push(c),
        }
    }
}

/// Go's xml printer (`Marshal` when `indent` is empty, `MarshalIndent(v, "", indent)` otherwise).
pub struct Printer {
    pub out: String,
    indent: &'static str,
    depth: usize,
    indented_in: bool,
    put_newline: bool,
}

impl Printer {
    pub fn new(indent: &'static str) -> Self {
        Printer {
            out: String::new(),
            indent,
            depth: 0,
            indented_in: false,
            put_newline: false,
        }
    }

    fn write_indent(&mut self, delta: i32) {
        if self.indent.is_empty() {
            return;
        }
        if delta < 0 {
            self.depth = self.depth.saturating_sub(1);
            if self.indented_in {
                self.indented_in = false;
                return;
            }
            self.indented_in = false;
        }
        if self.put_newline {
            self.out.push('\n');
        } else {
            self.put_newline = true;
        }
        for _ in 0..self.depth {
            self.out.push_str(self.indent);
        }
        if delta > 0 {
            self.depth += 1;
            self.indented_in = true;
        }
    }

    pub fn start(&mut self, name: &str, attrs: &[(&str, &str)]) {
        self.write_indent(1);
        self.out.push('<');
        self.out.push_str(name);
        for (k, v) in attrs {
            self.out.push(' ');
            self.out.push_str(k);
            self.out.push_str("=\"");
            escape_into(&mut self.out, v);
            self.out.push('"');
        }
        self.out.push('>');
    }

    pub fn end(&mut self, name: &str) {
        self.write_indent(-1);
        self.out.push_str("</");
        self.out.push_str(name);
        self.out.push('>');
    }

    pub fn text(&mut self, s: &str) {
        escape_into(&mut self.out, s);
    }

    /// `<name>text</name>`.
    pub fn leaf(&mut self, name: &str, text: &str) {
        self.start(name, &[]);
        self.text(text);
        self.end(name);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_basic_document() {
        let d = parse_document(
            b"<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE tv SYSTEM \"x.dtd\">\n<tv a='1'><x:c id=\"&lt;&#65;&#x42;\">t<![CDATA[<z>]]>u<!-- c --></x:c><e/></tv>trailing",
        )
        .unwrap();
        assert_eq!(d.name, "tv");
        let c: Vec<_> = d.elems().collect();
        assert_eq!(c[0].name, "c");
        assert_eq!(c[0].attr("id"), Some("<AB"));
        assert_eq!(c[0].text(), "t<z>u");
        assert_eq!(c[1].name, "e");
    }

    #[test]
    fn go_errors() {
        assert_eq!(parse_document(b"").unwrap_err(), "EOF");
        assert_eq!(
            parse_document(b"<a>\n<b></a>").unwrap_err(),
            "XML syntax error on line 2: element <b> closed by </a>"
        );
        assert_eq!(
            parse_document(b"<a>").unwrap_err(),
            "XML syntax error on line 1: unexpected EOF"
        );
        assert_eq!(
            parse_document(b"<?xml version=\"1.0\" encoding=\"ISO-8859-1\"?><a/>").unwrap_err(),
            "xml: encoding \"ISO-8859-1\" declared but Decoder.CharsetReader is nil"
        );
        assert!(
            parse_document(b"<a>&nbsp;</a>")
                .unwrap_err()
                .contains("invalid character entity &nbsp")
        );
        assert!(parse_document(b"<a x=1/>").is_err());
    }

    #[test]
    fn printer_matches_go_indent() {
        let mut p = Printer::new("\t");
        p.start("review", &[]);
        p.text("Gut");
        p.leaf("type", "");
        p.end("review");
        assert_eq!(p.out, "<review>Gut\n\t<type></type>\n</review>");
        let mut p = Printer::new("");
        p.start("a", &[("k", "\"&\n")]);
        p.leaf("b", "<");
        p.end("a");
        assert_eq!(p.out, "<a k=\"&#34;&amp;&#xA;\"><b>&lt;</b></a>");
    }
}
