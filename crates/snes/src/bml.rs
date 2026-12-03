//! BML (bsnes markup language) parser and query engine.
//! Port of nall/string/markup/{bml,find}.hpp.

use std::fmt::Write;

#[derive(Clone, Debug, Default)]
pub struct Node {
    pub name: String,
    pub value: String,
    pub children: Vec<Node>,
    depth: usize,
}

/// nall `string::match`: glob matching with `*` and `?`.
pub fn glob_match(text: &str, pattern: &str) -> bool {
    let t = text.as_bytes();
    let p = pattern.as_bytes();
    let (mut ti, mut pi) = (0usize, 0usize);
    let (mut star_p, mut star_t) = (usize::MAX, 0usize);
    while ti < t.len() {
        if pi < p.len() && (p[pi] == b'?' || p[pi] == t[ti]) {
            ti += 1;
            pi += 1;
        } else if pi < p.len() && p[pi] == b'*' {
            star_p = pi;
            star_t = ti;
            pi += 1;
        } else if star_p != usize::MAX {
            pi = star_p + 1;
            star_t += 1;
            ti = star_t;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == b'*' {
        pi += 1;
    }
    pi == p.len()
}

/// nall `toNatural`: supports 0x / 0b / 0o prefixes, stops at the first invalid character.
pub fn natural(s: &str) -> u64 {
    let s = s.trim();
    let (digits, radix) = if let Some(r) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        (r, 16)
    } else if let Some(r) = s.strip_prefix("0b").or_else(|| s.strip_prefix("0B")) {
        (r, 2)
    } else if let Some(r) = s.strip_prefix("0o").or_else(|| s.strip_prefix("0O")) {
        (r, 8)
    } else if let Some(r) = s.strip_prefix('$') {
        (r, 16)
    } else if let Some(r) = s.strip_prefix('%') {
        (r, 2)
    } else {
        (s, 10)
    };
    let mut value: u64 = 0;
    for c in digits.chars() {
        match c.to_digit(radix) {
            Some(d) => value = value.wrapping_mul(radix as u64).wrapping_add(d as u64),
            None => break,
        }
    }
    value
}

/// nall `string::hex()` (no prefix).
pub fn hex(s: &str) -> u64 {
    let mut value: u64 = 0;
    for c in s.trim().chars() {
        match c.to_digit(16) {
            Some(d) => value = value.wrapping_mul(16).wrapping_add(d as u64),
            None => break,
        }
    }
    value
}

fn valid(c: u8) -> bool {
    c.is_ascii_uppercase() || c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-' || c == b'.'
}

impl Node {
    pub fn new(name: &str) -> Node {
        Node { name: name.to_string(), ..Default::default() }
    }

    /// Value with surrounding whitespace stripped.
    pub fn text(&self) -> String {
        self.value.trim().to_string()
    }

    pub fn natural(&self) -> u64 {
        natural(&self.text())
    }

    pub fn boolean(&self) -> bool {
        self.text() == "true"
    }

    /// Lookup the first node matching `path` (operator[]); returns None if absent.
    pub fn get(&self, path: &str) -> Option<&Node> {
        self.find(path).into_iter().next()
    }

    /// Text of the first matching node, or empty.
    pub fn at(&self, path: &str) -> String {
        self.get(path).map(|n| n.text()).unwrap_or_default()
    }

    pub fn nat(&self, path: &str) -> u64 {
        self.get(path).map(|n| n.natural()).unwrap_or(0)
    }

    pub fn find(&self, query: &str) -> Vec<&Node> {
        let mut result = Vec::new();
        self.find_into(query, &mut result);
        result
    }

    fn find_into<'a>(&'a self, query: &str, result: &mut Vec<&'a Node>) {
        let (first, rest) = match query.find('/') {
            Some(p) => (&query[..p], Some(&query[p + 1..])),
            None => (query, None),
        };
        let mut name = first.to_string();
        let mut rule = String::new();
        let (mut lo, mut hi) = (0u32, u32::MAX);

        if glob_match(&name, "*[*]") {
            let trimmed = name[..name.len() - 1].to_string();
            let (n, idx) = trimmed.split_once('[').unwrap();
            if let Some((a, b)) = idx.split_once('-') {
                lo = if a.is_empty() { 0 } else { natural(a) as u32 };
                hi = if b.is_empty() { u32::MAX } else { natural(b) as u32 };
            } else {
                lo = natural(idx) as u32;
                hi = lo;
            }
            name = n.to_string();
        }

        if glob_match(&name, "*(*)") {
            let trimmed = name[..name.len() - 1].to_string();
            let (n, r) = trimmed.split_once('(').unwrap();
            rule = r.to_string();
            name = n.to_string();
        }

        let mut position = 0u32;
        for node in &self.children {
            if !glob_match(&node.name, &name) {
                continue;
            }
            if !node.evaluate(&rule) {
                continue;
            }
            let inrange = position >= lo && position <= hi;
            position += 1;
            if !inrange {
                continue;
            }
            match rest {
                None => result.push(node),
                Some(r) => node.find_into(r, result),
            }
        }
    }

    fn evaluate(&self, query: &str) -> bool {
        if query.is_empty() {
            return true;
        }
        for rule in query.split(',') {
            #[derive(PartialEq)]
            enum C { Id, Eq, Ne, Lt, Le, Gt, Ge }
            let comparator = if glob_match(rule, "*!=*") {
                C::Ne
            } else if glob_match(rule, "*<=*") {
                C::Le
            } else if glob_match(rule, "*>=*") {
                C::Ge
            } else if glob_match(rule, "*=*") {
                C::Eq
            } else if glob_match(rule, "*<*") {
                C::Lt
            } else if glob_match(rule, "*>*") {
                C::Gt
            } else {
                C::Id
            };

            if comparator == C::Id {
                if !self.find(rule).is_empty() {
                    continue;
                }
                return false;
            }

            let sep = match comparator {
                C::Eq => "=",
                C::Ne => "!=",
                C::Lt => "<",
                C::Le => "<=",
                C::Gt => ">",
                C::Ge => ">=",
                C::Id => unreachable!(),
            };
            let (lhs, rhs) = rule.split_once(sep).unwrap();

            let mut data = self.value.trim().to_string();
            if !lhs.is_empty() {
                let r = self.find(lhs);
                if r.is_empty() {
                    return false;
                }
                data = r[0].text();
            }

            let ok = match comparator {
                C::Eq => glob_match(&data, rhs),
                C::Ne => !glob_match(&data, rhs),
                C::Lt => natural(&data) < natural(rhs),
                C::Le => natural(&data) <= natural(rhs),
                C::Gt => natural(&data) > natural(rhs),
                C::Ge => natural(&data) >= natural(rhs),
                C::Id => unreachable!(),
            };
            if ok {
                continue;
            }
            return false;
        }
        true
    }

    // ---- parsing ----

    fn parse_data(&mut self, line: &[u8], p: &mut usize) -> Result<(), &'static str> {
        let at = |i: usize| -> u8 { if i < line.len() { line[i] } else { 0 } };
        if at(*p) == b'=' && at(*p + 1) == b'"' {
            let mut length = 2;
            while at(*p + length) != 0 && at(*p + length) != b'\n' && at(*p + length) != b'"' {
                length += 1;
            }
            if at(*p + length) != b'"' {
                return Err("Unescaped value");
            }
            self.value = format!("{}\n", String::from_utf8_lossy(&line[*p + 2..*p + length]));
            *p += length + 1;
        } else if at(*p) == b'=' {
            let mut length = 1;
            while at(*p + length) != 0 && at(*p + length) != b'\n' && at(*p + length) != b'"' && at(*p + length) != b' ' {
                length += 1;
            }
            if at(*p + length) == b'"' {
                return Err("Illegal character in value");
            }
            self.value = format!("{}\n", String::from_utf8_lossy(&line[*p + 1..*p + length]));
            *p += length;
        } else if at(*p) == b':' {
            let mut length = 1;
            while at(*p + length) != 0 && at(*p + length) != b'\n' {
                length += 1;
            }
            let s = String::from_utf8_lossy(&line[*p + 1..*p + length]).to_string();
            self.value = format!("{}\n", trim_left_once(&s));
            *p += length;
        }
        Ok(())
    }

    fn parse_attributes(&mut self, line: &[u8], p: &mut usize) -> Result<(), &'static str> {
        while *p < line.len() && line[*p] != b'\n' {
            if line[*p] != b' ' {
                return Err("Invalid node name");
            }
            while *p < line.len() && line[*p] == b' ' {
                *p += 1;
            }
            if *p + 1 < line.len() && line[*p] == b'/' && line[*p + 1] == b'/' {
                break;
            }
            if *p >= line.len() {
                break;
            }
            let mut node = Node::default();
            let mut length = 0;
            while *p + length < line.len() && valid(line[*p + length]) {
                length += 1;
            }
            if length == 0 {
                return Err("Invalid attribute name");
            }
            node.name = String::from_utf8_lossy(&line[*p..*p + length]).to_string();
            *p += length;
            node.parse_data(line, p)?;
            if node.value.ends_with('\n') {
                node.value.pop();
            }
            self.children.push(node);
        }
        Ok(())
    }

    fn parse_node(&mut self, text: &[&str], y: &mut usize) -> Result<(), &'static str> {
        let line = text[*y].as_bytes();
        *y += 1;
        let mut p = read_depth(line);
        self.depth = p;
        let mut length = 0;
        while p + length < line.len() && valid(line[p + length]) {
            length += 1;
        }
        if length == 0 {
            return Err("Invalid node name");
        }
        self.name = String::from_utf8_lossy(&line[p..p + length]).to_string();
        p += length;
        self.parse_data(line, &mut p)?;
        self.parse_attributes(line, &mut p)?;

        while *y < text.len() {
            let l = text[*y].as_bytes();
            let depth = read_depth(l);
            if depth <= self.depth {
                break;
            }
            if l.get(depth) == Some(&b':') {
                let s = String::from_utf8_lossy(&l[depth + 1..]).to_string();
                self.value.push_str(trim_left_once(&s));
                self.value.push('\n');
                *y += 1;
                continue;
            }
            let mut node = Node::default();
            node.parse_node(text, y)?;
            self.children.push(node);
        }
        if self.value.ends_with('\n') {
            self.value.pop();
        }
        Ok(())
    }

    // ---- serialization (BML::serialize) ----
    pub fn serialize(&self) -> String {
        let mut out = String::new();
        for child in &self.children {
            child.serialize_into(&mut out, 0);
        }
        out
    }

    fn serialize_into(&self, out: &mut String, depth: usize) {
        for _ in 0..depth {
            out.push_str("  ");
        }
        out.push_str(&self.name);
        let mut lines = self.value.split('\n');
        let first = if self.value.is_empty() { None } else { lines.next() };
        if let Some(f) = first {
            let _ = write!(out, ": {}", f);
        }
        out.push('\n');
        for l in lines {
            for _ in 0..depth + 1 {
                out.push_str("  ");
            }
            let _ = writeln!(out, ": {}", l);
        }
        for child in &self.children {
            child.serialize_into(out, depth + 1);
        }
    }
}

fn trim_left_once(s: &str) -> &str {
    // nall trimLeft(spacing=" ", limit=1): strip ONE occurrence of the spacing string
    s.strip_prefix(' ').unwrap_or(s)
}

fn read_depth(line: &[u8]) -> usize {
    let mut d = 0;
    while d < line.len() && (line[d] == b'\t' || line[d] == b' ') {
        d += 1;
    }
    d
}

/// BML::unserialize. Returns a root node whose children are the top-level nodes.
pub fn unserialize(document: &str) -> Node {
    let mut root = Node::default();
    // normalize: strip \r, skip empty lines and comment lines
    let mut lines: Vec<&str> = Vec::new();
    for raw in document.split('\n') {
        let l = raw.trim_end_matches('\r');
        let t = l.trim_start_matches([' ', '\t']);
        if t.is_empty() || t.starts_with("//") {
            continue;
        }
        lines.push(l);
    }
    let mut y = 0;
    while y < lines.len() {
        let mut node = Node::default();
        if node.parse_node(&lines, &mut y).is_err() {
            // nall clears the whole document on parse errors
            return Node::default();
        }
        if node.depth > 0 {
            return Node::default();
        }
        root.children.push(node);
    }
    root
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_board() {
        let doc = unserialize(
            "board: LOROM\n  memory type=ROM content=Program\n    map address=00-7d,80-ff:8000-ffff mask=0x8000\n  memory type=RAM content=Save\n",
        );
        let b = doc.get("board").unwrap();
        assert_eq!(b.text(), "LOROM");
        let m = b.get("memory(type=ROM,content=Program)").unwrap();
        let maps = m.find("map");
        assert_eq!(maps.len(), 1);
        assert_eq!(maps[0].at("address"), "00-7d,80-ff:8000-ffff");
        assert_eq!(maps[0].nat("mask"), 0x8000);
        assert!(b.get("memory(type=RAM,content=Save)").is_some());
        assert!(b.get("memory(type=RAM,content=Internal)").is_none());
    }

    #[test]
    fn indexed() {
        let doc = unserialize("board\n  slot type=SufamiTurbo\n    a=1\n  slot type=SufamiTurbo\n    a=2\n");
        let b = doc.get("board").unwrap();
        assert_eq!(b.get("slot(type=SufamiTurbo)[1]").unwrap().at("a"), "2");
    }
}
