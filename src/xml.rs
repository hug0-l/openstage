//! Minimal XML parser/serializer for the `.wcst` document subset (std-only).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Node {
    pub name: String,
    pub attrs: Vec<(String, String)>,
    pub children: Vec<Node>,
    pub text: String,
}

impl Node {
    pub fn attr(&self, key: &str) -> Option<&str> {
        self.attrs.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
    }
}

fn unescape(s: &str) -> String {
    s.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"")
        .replace("&apos;", "'").replace("&amp;", "&")
}

pub fn escape(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => o.push_str("&amp;"),
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            '"' => o.push_str("&quot;"),
            _ => o.push(c),
        }
    }
    o
}

fn parse_tag_content(content: &str) -> Result<(String, Vec<(String, String)>, bool), String> {
    let c = content.trim();
    let self_close = c.ends_with('/');
    let c = if self_close { &c[..c.len() - 1] } else { c };
    let c = c.trim();
    let mut it = c.char_indices();
    let mut name_end = c.len();
    for (i, ch) in it.by_ref() {
        if ch.is_whitespace() {
            name_end = i;
            break;
        }
    }
    let name = c[..name_end].to_string();
    if name.is_empty() {
        return Err("empty tag name".into());
    }
    let mut attrs = Vec::new();
    let rest = &c[name_end..];
    let bytes = rest.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        while i < bytes.len() && (bytes[i] as char).is_whitespace() { i += 1; }
        if i >= bytes.len() { break; }
        let kstart = i;
        while i < bytes.len() && bytes[i] != b'=' && !(bytes[i] as char).is_whitespace() { i += 1; }
        let key = rest[kstart..i].to_string();
        while i < bytes.len() && (bytes[i] as char).is_whitespace() { i += 1; }
        if i >= bytes.len() || bytes[i] != b'=' {
            if key.is_empty() { break; }
            attrs.push((key, String::new()));
            continue;
        }
        i += 1;
        while i < bytes.len() && (bytes[i] as char).is_whitespace() { i += 1; }
        if i >= bytes.len() { return Err("dangling attribute".into()); }
        let q = bytes[i];
        if q != b'"' && q != b'\'' { return Err("attribute quote expected".into()); }
        i += 1;
        let vstart = i;
        while i < bytes.len() && bytes[i] != q { i += 1; }
        if i >= bytes.len() { return Err("unterminated attribute".into()); }
        let value = unescape(&rest[vstart..i]);
        i += 1;
        if !key.is_empty() { attrs.push((key, value)); }
    }
    Ok((name, attrs, self_close))
}

/// Parse an XML document; returns the root element. Comments / PI / DOCTYPE are skipped.
pub fn parse(src: &str) -> Result<Node, String> {
    let b = src.as_bytes();
    let mut i = 0usize;
    let mut stack: Vec<Node> = Vec::new();
    let mut root: Option<Node> = None;
    while i < b.len() {
        // text until next '<'
        let next = src[i..].find('<').map(|p| i + p).unwrap_or(b.len());
        if next > i {
            let txt = &src[i..next];
            if let Some(top) = stack.last_mut() {
                let t = txt.trim();
                if !t.is_empty() {
                    if !top.text.is_empty() { top.text.push(' '); }
                    top.text.push_str(&unescape(t));
                }
            }
            i = next;
            if i >= b.len() { break; }
        }
        // i points at '<'
        let rest = &src[i..];
        if rest.starts_with("<?") {
            match rest.find("?>") { Some(e) => { i += e + 2; continue; } None => return Err("unterminated processing instruction".into()) }
        }
        if rest.starts_with("<!--") {
            match rest.find("-->") { Some(e) => { i += e + 3; continue; } None => return Err("unterminated comment".into()) }
        }
        if rest.starts_with("<!") {
            match rest.find('>') { Some(e) => { i += e + 1; continue; } None => return Err("unterminated declaration".into()) }
        }
        if rest.starts_with("</") {
            let Some(e) = rest.find('>') else { return Err("unterminated closing tag".into()) };
            let name = rest[2..e].trim().to_string();
            let Some(node) = stack.pop() else { return Err("unexpected closing tag".into()) };
            if node.name != name { return Err(format!("mismatched closing tag: {} vs {}", node.name, name)); }
            i += e + 1;
            if let Some(parent) = stack.last_mut() { parent.children.push(node); } else { root = Some(node); }
            continue;
        }
        // opening tag: find '>' outside quotes
        let mut j = 1usize;
        let mut q: Option<u8> = None;
        let mut found = None;
        while j < rest.len() {
            let ch = rest.as_bytes()[j];
            if let Some(qc) = q {
                if ch == qc { q = None; }
            } else if ch == b'"' || ch == b'\'' {
                q = Some(ch);
            } else if ch == b'>' {
                found = Some(j);
                break;
            }
            j += 1;
        }
        let Some(end) = found else { return Err("unterminated tag".into()) };
        let (name, attrs, self_close) = parse_tag_content(&rest[1..end])?;
        let node = Node { name, attrs, children: Vec::new(), text: String::new() };
        i += end + 1;
        if self_close {
            if let Some(parent) = stack.last_mut() { parent.children.push(node); } else if root.is_none() { root = Some(node); } else { return Err("multiple roots".into()); }
        } else {
            stack.push(node);
        }
    }
    if !stack.is_empty() { return Err("unclosed elements".into()); }
    root.ok_or_else(|| "no root element".into())
}

fn write_node(node: &Node, out: &mut String, indent: usize) {
    for _ in 0..indent { out.push('\t'); }
    out.push('<');
    out.push_str(&node.name);
    for (k, v) in &node.attrs {
        out.push(' ');
        out.push_str(k);
        out.push_str("=\"");
        out.push_str(&escape(v));
        out.push('"');
    }
    if node.children.is_empty() && node.text.is_empty() {
        out.push_str(" />\n");
        return;
    }
    out.push('>');
    if node.children.is_empty() {
        out.push_str(&escape(&node.text));
        out.push_str("</");
        out.push_str(&node.name);
        out.push_str(">\n");
        return;
    }
    out.push('\n');
    for c in &node.children { write_node(c, out, indent + 1); }
    for _ in 0..indent { out.push('\t'); }
    out.push_str("</");
    out.push_str(&node.name);
    out.push_str(">\n");
}

pub fn to_string(root: &Node) -> String {
    let mut out = String::from("<?xml version=\"1.0\" encoding=\"utf-8\"?>\n");
    write_node(root, &mut out, 0);
    out
}
