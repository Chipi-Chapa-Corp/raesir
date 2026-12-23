//! Small read-only Valve KeyValues parser. Keep duplicate keys (e.g. depots).
#[derive(Debug, Clone)]
pub enum Value {
    Text(String),
    Object(Vec<(String, Value)>),
}

impl Value {
    pub fn get(&self, name: &str) -> Option<&Value> {
        self.entries()?
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v)
    }
    pub fn text(&self) -> Option<&str> {
        match self {
            Self::Text(s) => Some(s),
            _ => None,
        }
    }
    pub fn entries(&self) -> Option<&[(String, Value)]> {
        match self {
            Self::Object(v) => Some(v),
            _ => None,
        }
    }
    pub fn field(&self, name: &str) -> Option<&str> {
        self.get(name)?.text()
    }
}

pub fn parse(input: &str) -> Result<Value, String> {
    let trimmed = input.trim_start_matches('\u{feff}');
    let mut p = Parser {
        input: trimmed,
        bytes: trimmed.as_bytes(),
        pos: 0,
    };
    p.object(false, 0)
}

struct Parser<'a> {
    input: &'a str,
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Parser<'a> {
    fn skip(&mut self) {
        let len = self.bytes.len();
        loop {
            while self.pos < len {
                let b = self.bytes[self.pos];
                if matches!(b, b' ' | b'\t' | b'\r' | b'\n') {
                    self.pos += 1;
                } else if b >= 0x80 {
                    if let Some(c) = self.input[self.pos..].chars().next()
                        && c.is_whitespace()
                    {
                        self.pos += c.len_utf8();
                        continue;
                    }
                    break;
                } else {
                    break;
                }
            }
            if self.pos + 1 < len && self.bytes[self.pos] == b'/' && self.bytes[self.pos + 1] == b'/'
            {
                self.pos += 2;
                while self.pos < len {
                    let b = self.bytes[self.pos];
                    self.pos += 1;
                    if b == b'\n' {
                        break;
                    }
                }
            } else {
                break;
            }
        }
    }

    fn token(&mut self) -> Result<String, String> {
        self.skip();
        let len = self.bytes.len();
        if self.pos < len && self.bytes[self.pos] == b'"' {
            self.pos += 1;
            let start = self.pos;
            while self.pos < len {
                match self.bytes[self.pos] {
                    b'"' => {
                        let s = self.input[start..self.pos].to_owned();
                        self.pos += 1;
                        return Ok(s);
                    }
                    b'\\' => {
                        let mut out = String::with_capacity(self.pos - start + 16);
                        out.push_str(&self.input[start..self.pos]);
                        return self.quoted_escaped(out);
                    }
                    _ => self.pos += 1,
                }
            }
            Err("Unterminated quoted string".into())
        } else {
            let start = self.pos;
            while self.pos < len {
                let b = self.bytes[self.pos];
                if matches!(b, b' ' | b'\t' | b'\r' | b'\n' | b'{' | b'}') {
                    break;
                }
                if b >= 0x80 {
                    if let Some(c) = self.input[self.pos..].chars().next() {
                        if c.is_whitespace() {
                            break;
                        }
                        self.pos += c.len_utf8();
                        continue;
                    }
                    break;
                }
                self.pos += 1;
            }
            if self.pos == start {
                Err("Expected a key or value".into())
            } else {
                Ok(self.input[start..self.pos].to_owned())
            }
        }
    }

    fn quoted_escaped(&mut self, mut out: String) -> Result<String, String> {
        let len = self.bytes.len();
        let mut chunk_start = self.pos;
        while self.pos < len {
            match self.bytes[self.pos] {
                b'"' => {
                    out.push_str(&self.input[chunk_start..self.pos]);
                    self.pos += 1;
                    return Ok(out);
                }
                b'\\' => {
                    out.push_str(&self.input[chunk_start..self.pos]);
                    self.pos += 1;
                    if self.pos >= len {
                        return Err("Unterminated escape".into());
                    }
                    match self.bytes[self.pos] {
                        b'"' => {
                            out.push('"');
                            self.pos += 1;
                        }
                        b'\\' => {
                            out.push('\\');
                            self.pos += 1;
                        }
                        _ => {
                            let c = self.input[self.pos..].chars().next().unwrap();
                            out.push('\\');
                            out.push(c);
                            self.pos += c.len_utf8();
                        }
                    }
                    chunk_start = self.pos;
                }
                _ => self.pos += 1,
            }
        }
        Err("Unterminated quoted string".into())
    }

    fn object(&mut self, nested: bool, depth: usize) -> Result<Value, String> {
        if depth > 64 {
            return Err("KeyValues nesting limit exceeded".into());
        }
        let mut entries = Vec::new();
        let len = self.bytes.len();
        loop {
            self.skip();
            match self.bytes.get(self.pos).copied() {
                None if nested => return Err("Unclosed object".into()),
                None => return Ok(Value::Object(entries)),
                Some(b'}') if nested => {
                    self.pos += 1;
                    return Ok(Value::Object(entries));
                }
                Some(b'}') => return Err("Unexpected closing brace".into()),
                _ => {}
            }
            let key = self.token()?;
            self.skip();
            let value = if self.pos < len && self.bytes[self.pos] == b'{' {
                self.pos += 1;
                self.object(true, depth + 1)?
            } else {
                Value::Text(self.token()?)
            };
            entries.push((key, value));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn comments_unicode_backslashes_and_case() {
        let v = parse(
            "\u{feff}// comment\n libraryfolders { 0 { path \"D:\\\\Games\" } 1 \"/mnt/é\" }",
        )
        .unwrap();
        let root = v.get("LibraryFolders").unwrap();
        assert_eq!(root.get("0").unwrap().field("path"), Some("D:\\Games"));
        assert_eq!(root.field("1"), Some("/mnt/é"));
        assert!(parse("a { b \"unfinished").is_err());
        assert!(parse("}").is_err());
        let escaped = parse("a { b \"say \\\"hi\\\" \\n \\é\" }").unwrap();
        assert_eq!(escaped.get("a").unwrap().field("b"), Some("say \"hi\" \\n \\é"));
        assert!(parse("a \"\\").is_err());
    }
}
