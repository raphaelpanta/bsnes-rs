//! Minimal BML (bsnes markup language) reader, sufficient for `.shader` manifests.
//! Parsing logic follows nall/string/markup/bml.hpp (adapted from the `snes` crate's
//! parser, copied here to keep this crate independent).

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Node {
    pub name: String,
    pub value: String,
    pub children: Vec<Node>,
    depth: usize,
}

fn valid(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'-' || c == b'.'
}

/// nall `string::strip()` whitespace set.
pub(crate) fn strip(s: &str) -> &str {
    s.trim_matches([' ', '\t', '\r', '\n'])
}

impl Node {
    /// nall `Markup::Node::text()`: value with surrounding whitespace stripped.
    pub fn text(&self) -> String {
        strip(&self.value).to_string()
    }

    /// nall `operator[]`: first direct child with the given name.
    pub fn get(&self, name: &str) -> Option<&Node> {
        self.children.iter().find(|c| c.name == name)
    }

    /// Text of the first child with the given name, or "" (nall returns an empty node).
    pub fn at(&self, name: &str) -> String {
        self.get(name).map(|n| n.text()).unwrap_or_default()
    }

    /// nall `find(name)`: all direct children with the given name.
    pub fn find<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a Node> + 'a {
        self.children.iter().filter(move |c| c.name == name)
    }

    fn parse_data(&mut self, line: &[u8], p: &mut usize) -> Result<(), &'static str> {
        let at = |i: usize| -> u8 { line.get(i).copied().unwrap_or(0) };
        if at(*p) == b'=' && at(*p + 1) == b'"' {
            let mut length = 2;
            while at(*p + length) != 0 && at(*p + length) != b'"' {
                length += 1;
            }
            if at(*p + length) != b'"' {
                return Err("Unescaped value");
            }
            self.value = format!("{}\n", String::from_utf8_lossy(&line[*p + 2..*p + length]));
            *p += length + 1;
        } else if at(*p) == b'=' {
            let mut length = 1;
            while at(*p + length) != 0 && at(*p + length) != b'"' && at(*p + length) != b' ' {
                length += 1;
            }
            if at(*p + length) == b'"' {
                return Err("Illegal character in value");
            }
            self.value = format!("{}\n", String::from_utf8_lossy(&line[*p + 1..*p + length]));
            *p += length;
        } else if at(*p) == b':' {
            let s = String::from_utf8_lossy(&line[*p + 1..]).to_string();
            self.value = format!("{}\n", s.strip_prefix(' ').unwrap_or(&s));
            *p = line.len();
        }
        Ok(())
    }

    fn parse_attributes(&mut self, line: &[u8], p: &mut usize) -> Result<(), &'static str> {
        while *p < line.len() {
            if line[*p] != b' ' {
                return Err("Invalid node name");
            }
            while *p < line.len() && line[*p] == b' ' {
                *p += 1;
            }
            if *p >= line.len() || (line[*p] == b'/' && line.get(*p + 1) == Some(&b'/')) {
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
                self.value.push_str(s.strip_prefix(' ').unwrap_or(&s));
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
}

fn read_depth(line: &[u8]) -> usize {
    line.iter().take_while(|&&c| c == b'\t' || c == b' ').count()
}

/// nall `BML::unserialize`. Returns a root node whose children are the top-level nodes.
/// On a parse error the whole document is empty (as in nall).
pub fn unserialize(document: &str) -> Node {
    let mut root = Node::default();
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
        if node.parse_node(&lines, &mut y).is_err() || node.depth > 0 {
            return Node::default();
        }
        root.children.push(node);
    }
    root
}
