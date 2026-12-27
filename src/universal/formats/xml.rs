//! Minimal, panic-free XML escaping and tree parsing helpers for codecs.
//!
//! Keeps `unipn` free of external XML dependencies while supporting nested
//! elements, single- and double-quoted attributes, comments, CDATA sections,
//! XML declarations, and standard/numeric character entities.

/// A parsed XML element node.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct XmlNode {
    pub name: String,
    pub attrs: Vec<(String, String)>,
    pub text: String,
    pub children: Vec<XmlNode>,
}

impl XmlNode {
    /// Look up an attribute value by exact name.
    pub fn attr(&self, name: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }

    /// Return the first direct child element matching `name`.
    pub fn child(&self, name: &str) -> Option<&XmlNode> {
        self.children.iter().find(|c| c.name == name)
    }

    /// Iterate over all direct child elements matching `name`.
    pub fn children_named<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a XmlNode> {
        self.children.iter().filter(move |c| c.name == name)
    }

    /// Extract the trimmed text content of a child `<name><text>...</text></name>`
    /// element, falling back to `<name>...</name>`.
    pub fn child_text_nested(&self, child_name: &str, inner_name: &str) -> Option<String> {
        let child = self.child(child_name)?;
        if let Some(inner) = child.child(inner_name) {
            let trimmed = inner.text.trim();
            Some(trimmed.to_string())
        } else {
            let trimmed = child.text.trim();
            if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_string())
            }
        }
    }
}

/// Escape text and attribute content for XML output.
pub fn xml_escape(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    out
}

/// Decode standard and numeric XML character entities.
pub fn xml_unescape(input: &str) -> Result<String, String> {
    if !input.contains('&') {
        return Ok(input.to_string());
    }
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let after = &rest[amp + 1..];
        let Some(semi) = after.find(';') else {
            return Err("unterminated XML entity reference".to_string());
        };
        let entity = &after[..semi];
        match entity {
            "amp" => out.push('&'),
            "lt" => out.push('<'),
            "gt" => out.push('>'),
            "quot" => out.push('"'),
            "apos" => out.push('\''),
            _ if entity.starts_with("#x") || entity.starts_with("#X") => {
                let code = u32::from_str_radix(&entity[2..], 16)
                    .map_err(|_| format!("invalid hex XML entity '&{entity};'"))?;
                let ch = char::from_u32(code)
                    .ok_or_else(|| format!("out-of-range XML codepoint '&{entity};'"))?;
                out.push(ch);
            }
            _ if entity.starts_with('#') => {
                let code = entity[1..]
                    .parse::<u32>()
                    .map_err(|_| format!("invalid numeric XML entity '&{entity};'"))?;
                let ch = char::from_u32(code)
                    .ok_or_else(|| format!("out-of-range XML codepoint '&{entity};'"))?;
                out.push(ch);
            }
            _ => return Err(format!("unknown XML entity '&{entity};'")),
        }
        rest = &after[semi + 1..];
    }
    out.push_str(rest);
    Ok(out)
}

const MAX_XML_DEPTH: usize = 256;

/// Parse an XML document into its top-level element nodes.
pub fn parse_xml(input: &str) -> Result<Vec<XmlNode>, String> {
    let mut parser = Parser { input, pos: 0 };
    let mut roots = Vec::new();
    while parser.skip_ws_and_misc()? {
        if parser.starts_with("</") {
            return Err("unexpected closing XML tag at root".to_string());
        }
        roots.push(parser.parse_element(0)?);
    }
    if roots.is_empty() {
        return Err("XML input contains no root element".to_string());
    }
    Ok(roots)
}

struct Parser<'a> {
    input: &'a str,
    pos: usize,
}

impl<'a> Parser<'a> {
    fn rest(&self) -> &'a str {
        &self.input[self.pos..]
    }

    fn starts_with(&self, pat: &str) -> bool {
        self.rest().starts_with(pat)
    }

    fn skip_ws(&mut self) {
        let skipped = self
            .rest()
            .bytes()
            .take_while(|b| b.is_ascii_whitespace())
            .count();
        self.pos += skipped;
    }

    fn skip_ws_and_misc(&mut self) -> Result<bool, String> {
        loop {
            self.skip_ws();
            if self.pos >= self.input.len() {
                return Ok(false);
            }
            if self.starts_with("<?") {
                let Some(end) = self.rest().find("?>") else {
                    return Err("unterminated XML processing instruction".to_string());
                };
                self.pos += end + 2;
                continue;
            }
            if self.starts_with("<!--") {
                let Some(end) = self.rest().find("-->") else {
                    return Err("unterminated XML comment".to_string());
                };
                self.pos += end + 3;
                continue;
            }
            if self.starts_with("<!DOCTYPE")
                && self
                    .rest()
                    .as_bytes()
                    .get(9)
                    .is_none_or(|b| b.is_ascii_whitespace() || matches!(b, b'>' | b'['))
            {
                self.skip_doctype()?;
                continue;
            }
            return Ok(true);
        }
    }

    fn skip_doctype(&mut self) -> Result<(), String> {
        self.pos += 9;
        let mut in_subset = false;
        while self.pos < self.input.len() {
            if in_subset && self.starts_with("<!--") {
                let Some(end) = self.rest().find("-->") else {
                    return Err("unterminated XML comment".to_string());
                };
                self.pos += end + 3;
                continue;
            }
            let ch = self.rest().chars().next().unwrap();
            if ch == '"' || ch == '\'' {
                self.pos += 1;
                let Some(end) = self.rest().find(ch) else {
                    return Err("unterminated string in XML DOCTYPE".to_string());
                };
                self.pos += end + 1;
            } else if ch == '[' && !in_subset {
                in_subset = true;
                self.pos += 1;
            } else if ch == ']' && in_subset {
                in_subset = false;
                self.pos += 1;
            } else if ch == '>' && !in_subset {
                self.pos += 1;
                return Ok(());
            } else {
                self.pos += ch.len_utf8();
            }
        }
        Err("unterminated XML DOCTYPE declaration".to_string())
    }

    fn parse_name(&mut self) -> Result<String, String> {
        let len = self
            .rest()
            .bytes()
            .take_while(|b| {
                b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b':' | b'.')
            })
            .count();
        if len == 0 {
            return Err("expected XML name".to_string());
        }
        let name = self.rest()[..len].to_string();
        self.pos += len;
        Ok(name)
    }

    fn parse_attr_value(&mut self) -> Result<String, String> {
        self.skip_ws();
        let quote = self
            .rest()
            .chars()
            .next()
            .ok_or_else(|| "expected attribute quote".to_string())?;
        if quote != '"' && quote != '\'' {
            return Err("expected quoted XML attribute value".to_string());
        }
        self.pos += quote.len_utf8();
        let Some(end) = self.rest().find(quote) else {
            return Err("unterminated XML attribute value".to_string());
        };
        let raw = &self.rest()[..end];
        self.pos += end + quote.len_utf8();
        xml_unescape(raw)
    }

    fn parse_element(&mut self, depth: usize) -> Result<XmlNode, String> {
        if depth >= MAX_XML_DEPTH {
            return Err(format!(
                "XML nesting exceeds maximum depth ({MAX_XML_DEPTH})"
            ));
        }
        if !self.starts_with("<") {
            return Err("expected '<' starting XML element".to_string());
        }
        self.pos += 1;
        let name = self.parse_name()?;
        let mut attrs = Vec::new();
        let self_closing = loop {
            self.skip_ws();
            if self.pos >= self.input.len() {
                return Err(format!("unterminated opening tag '<{name}>'"));
            }
            if self.starts_with("/>") {
                self.pos += 2;
                break true;
            }
            if self.starts_with(">") {
                self.pos += 1;
                break false;
            }
            let attr_name = self.parse_name()?;
            self.skip_ws();
            if !self.starts_with("=") {
                return Err(format!("expected '=' after attribute '{attr_name}'"));
            }
            self.pos += 1;
            let value = self.parse_attr_value()?;
            attrs.push((attr_name, value));
        };

        let mut node = XmlNode {
            name,
            attrs,
            text: String::new(),
            children: Vec::new(),
        };
        if self_closing {
            return Ok(node);
        }

        loop {
            if self.pos >= self.input.len() {
                return Err(format!("unclosed XML element '<{}>'", node.name));
            }
            if self.starts_with("</") {
                self.pos += 2;
                let close_name = self.parse_name()?;
                self.skip_ws();
                if !self.starts_with(">") {
                    return Err(format!("unterminated closing tag '</{close_name}'"));
                }
                self.pos += 1;
                if close_name != node.name {
                    return Err(format!(
                        "mismatched closing tag '</{close_name}>' for '<{}>'",
                        node.name
                    ));
                }
                return Ok(node);
            }
            if self.starts_with("<!--") {
                let Some(end) = self.rest().find("-->") else {
                    return Err("unterminated XML comment".to_string());
                };
                self.pos += end + 3;
                continue;
            }
            if self.starts_with("<![CDATA[") {
                self.pos += 9;
                let Some(end) = self.rest().find("]]>") else {
                    return Err("unterminated CDATA section".to_string());
                };
                node.text.push_str(&self.rest()[..end]);
                self.pos += end + 3;
                continue;
            }
            if self.starts_with("<?") {
                let Some(end) = self.rest().find("?>") else {
                    return Err("unterminated XML processing instruction".to_string());
                };
                self.pos += end + 2;
                continue;
            }
            if self.starts_with("<") {
                node.children.push(self.parse_element(depth + 1)?);
                continue;
            }
            let next_lt = self.rest().find('<').unwrap_or(self.rest().len());
            let decoded = xml_unescape(&self.rest()[..next_lt])?;
            node.text.push_str(&decoded);
            self.pos += next_lt;
        }
    }
}
