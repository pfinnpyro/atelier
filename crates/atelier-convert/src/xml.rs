//! A small XML reader. Names lose their namespace prefix, which Word and
//! OpenDocument files never need to tell elements apart in context. No
//! entity is ever expanded beyond the five XML has and character numbers.

const MAX_DEPTH: usize = 200;
const MAX_NODES: usize = 4_000_000;

#[derive(Debug, Default)]
pub struct Node {
    pub name: String,
    pub attrs: Vec<(String, String)>,
    pub kids: Vec<Kid>,
}

#[derive(Debug)]
pub enum Kid {
    El(Node),
    Text(String),
}

impl Node {
    pub fn attr(&self, name: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }

    pub fn els(&self) -> impl Iterator<Item = &Node> {
        self.kids.iter().filter_map(|k| match k {
            Kid::El(n) => Some(n),
            Kid::Text(_) => None,
        })
    }

    pub fn child(&self, name: &str) -> Option<&Node> {
        self.els().find(|n| n.name == name)
    }

    /// The first element of this name at any depth.
    pub fn find(&self, name: &str) -> Option<&Node> {
        self.els().find_map(|n| {
            if n.name == name {
                Some(n)
            } else {
                n.find(name)
            }
        })
    }

    pub fn text(&self) -> String {
        let mut s = String::new();
        self.gather(&mut s);
        s
    }

    fn gather(&self, out: &mut String) {
        for k in &self.kids {
            match k {
                Kid::Text(t) => out.push_str(t),
                Kid::El(n) => n.gather(out),
            }
        }
    }

    /// A child's `val`.
    pub fn val(&self, child: &str) -> Option<&str> {
        self.child(child).and_then(|n| n.attr("val"))
    }
}

fn local(name: &str) -> &str {
    name.rsplit(':').next().unwrap_or(name)
}

fn decode(bytes: &[u8]) -> String {
    let wide = |le: bool| {
        let units: Vec<u16> = bytes[2..]
            .chunks_exact(2)
            .map(|c| {
                if le {
                    u16::from_le_bytes([c[0], c[1]])
                } else {
                    u16::from_be_bytes([c[0], c[1]])
                }
            })
            .collect();
        String::from_utf16_lossy(&units)
    };
    match bytes {
        [0xff, 0xfe, ..] => wide(true),
        [0xfe, 0xff, ..] => wide(false),
        [0xef, 0xbb, 0xbf, rest @ ..] => String::from_utf8_lossy(rest).into_owned(),
        _ => String::from_utf8_lossy(bytes).into_owned(),
    }
}

fn unescape(s: &str) -> String {
    if !s.contains('&') {
        return s.to_owned();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let end = rest.find(';').filter(|&e| e <= 12);
        let c = end.and_then(|e| match &rest[1..e] {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            n => {
                let n = n.strip_prefix('#')?;
                let v = match n.strip_prefix('x') {
                    Some(h) => u32::from_str_radix(h, 16).ok()?,
                    None => n.parse().ok()?,
                };
                char::from_u32(v)
            }
        });
        match (c, end) {
            (Some(c), Some(e)) => {
                out.push(c);
                rest = &rest[e + 1..];
            }
            _ => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

pub fn parse(bytes: &[u8]) -> Result<Node, String> {
    let text = decode(bytes);
    let mut rest = text.as_str();
    let mut stack = vec![Node::default()];
    let mut nodes = 0usize;
    let broken = || "the document's XML is damaged".to_string();
    while !rest.is_empty() {
        let Some(open) = rest.find('<') else {
            break;
        };
        if open > 0 && stack.len() > 1 {
            let t = unescape(&rest[..open]);
            push_text(&mut stack, t);
        }
        rest = &rest[open..];
        if let Some(r) = rest.strip_prefix("<!--") {
            rest = &r[r.find("-->").ok_or_else(broken)? + 3..];
        } else if let Some(r) = rest.strip_prefix("<![CDATA[") {
            let e = r.find("]]>").ok_or_else(broken)?;
            push_text(&mut stack, r[..e].to_owned());
            rest = &r[e + 3..];
        } else if let Some(r) = rest.strip_prefix("<?") {
            rest = &r[r.find("?>").ok_or_else(broken)? + 2..];
        } else if rest.starts_with("<!") {
            return Err("the document's XML declares a DTD, which is not accepted".into());
        } else if let Some(r) = rest.strip_prefix("</") {
            let e = r.find('>').ok_or_else(broken)?;
            let node = stack.pop().ok_or_else(broken)?;
            if node.name != local(r[..e].trim()) {
                return Err(broken());
            }
            stack
                .last_mut()
                .ok_or_else(broken)?
                .kids
                .push(Kid::El(node));
            rest = &r[e + 1..];
        } else {
            let (node, closed, after) = tag(&rest[1..]).ok_or_else(broken)?;
            nodes += 1;
            if nodes > MAX_NODES || stack.len() > MAX_DEPTH {
                return Err("the document is too large or too deeply nested".into());
            }
            rest = after;
            if closed {
                if let Some(top) = stack.last_mut() {
                    top.kids.push(Kid::El(node));
                }
            } else {
                stack.push(node);
            }
        }
    }
    if stack.len() != 1 {
        return Err(broken());
    }
    let root = stack.pop().ok_or_else(broken)?;
    root.kids
        .into_iter()
        .find_map(|k| match k {
            Kid::El(n) => Some(n),
            Kid::Text(_) => None,
        })
        .ok_or_else(broken)
}

fn push_text(stack: &mut [Node], t: String) {
    if let Some(top) = stack.last_mut() {
        match top.kids.last_mut() {
            Some(Kid::Text(s)) => s.push_str(&t),
            _ => top.kids.push(Kid::Text(t)),
        }
    }
}

fn tag(s: &str) -> Option<(Node, bool, &str)> {
    let end = s.find(|c: char| c.is_whitespace() || c == '>' || c == '/')?;
    let mut node = Node {
        name: local(&s[..end]).to_owned(),
        ..Node::default()
    };
    let mut rest = s[end..].trim_start();
    loop {
        if let Some(r) = rest.strip_prefix("/>") {
            return Some((node, true, r));
        }
        if let Some(r) = rest.strip_prefix('>') {
            return Some((node, false, r));
        }
        let eq = rest.find('=')?;
        let name = rest[..eq].trim();
        rest = rest[eq + 1..].trim_start();
        let q = rest.chars().next().filter(|c| *c == '"' || *c == '\'')?;
        let close = rest[1..].find(q)? + 1;
        if !name.starts_with("xmlns") {
            node.attrs
                .push((local(name).to_owned(), unescape(&rest[1..close])));
        }
        rest = rest[close + 1..].trim_start();
    }
}
