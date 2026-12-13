//! A small element tree over `quick-xml`'s events.
//!
//! The `.drawio` file is read into this tree so that every element and attribute
//! `NetStacks` does not understand is kept and written back as it was. Only what
//! draw.io produces is supported: elements, attributes, text, and CDATA. Comments,
//! processing instructions and a doctype are dropped.

use quick_xml::events::{BytesStart, Event};
use quick_xml::{Reader, XmlVersion};

/// A child of an element.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Node {
    /// A child element.
    Element(Element),
    /// Character data (never whitespace-only).
    Text(String),
}

/// One XML element.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Element {
    /// The tag name.
    pub name: String,
    /// Attributes in file order.
    pub attrs: Vec<(String, String)>,
    /// Children in file order.
    pub children: Vec<Node>,
}

/// Why a document did not parse.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("the XML is not well formed: {0}")]
pub struct XmlError(pub String);

impl Element {
    /// A new element with no attributes or children.
    #[must_use]
    pub fn new(name: &str) -> Self {
        Self {
            name: name.to_owned(),
            ..Self::default()
        }
    }

    /// The value of attribute `key`.
    #[must_use]
    pub fn attr(&self, key: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(name, _)| name == key)
            .map(|(_, value)| value.as_str())
    }

    /// Set attribute `key`, keeping its place if it exists.
    pub fn set_attr(&mut self, key: &str, value: impl Into<String>) {
        let value = value.into();
        match self.attrs.iter_mut().find(|(name, _)| name == key) {
            Some(slot) => slot.1 = value,
            None => self.attrs.push((key.to_owned(), value)),
        }
    }

    /// Remove attribute `key` and return its value.
    pub fn take_attr(&mut self, key: &str) -> Option<String> {
        let at = self.attrs.iter().position(|(name, _)| name == key)?;
        Some(self.attrs.remove(at).1)
    }

    /// Builder form of [`Element::set_attr`].
    #[must_use]
    pub fn with_attr(mut self, key: &str, value: impl Into<String>) -> Self {
        self.set_attr(key, value);
        self
    }

    /// Builder form of adding a child element.
    #[must_use]
    pub fn with_child(mut self, child: Element) -> Self {
        self.children.push(Node::Element(child));
        self
    }

    /// The child elements.
    pub fn elements(&self) -> impl Iterator<Item = &Element> {
        self.children.iter().filter_map(|node| match node {
            Node::Element(element) => Some(element),
            Node::Text(_) => None,
        })
    }

    /// The first child element called `name`.
    #[must_use]
    pub fn child(&self, name: &str) -> Option<&Element> {
        self.elements().find(|element| element.name == name)
    }

    /// All the text directly inside this element.
    #[must_use]
    pub fn text(&self) -> String {
        self.children
            .iter()
            .filter_map(|node| match node {
                Node::Text(text) => Some(text.as_str()),
                Node::Element(_) => None,
            })
            .collect()
    }
}

fn start_element(start: &BytesStart<'_>) -> Result<Element, XmlError> {
    let name = String::from_utf8_lossy(start.name().as_ref()).into_owned();
    let mut element = Element::new(&name);
    for attribute in start.attributes() {
        let attribute = attribute.map_err(|error| XmlError(error.to_string()))?;
        let key = String::from_utf8_lossy(attribute.key.as_ref()).into_owned();
        let value = attribute
            .normalized_value(XmlVersion::Implicit1_0)
            .map_err(|error| XmlError(error.to_string()))?;
        element.attrs.push((key, value.into_owned()));
    }
    Ok(element)
}

fn reference(name: &str) -> Result<char, XmlError> {
    let bad = || XmlError(format!("unknown reference &{name};"));
    match name {
        "lt" => Ok('<'),
        "gt" => Ok('>'),
        "amp" => Ok('&'),
        "apos" => Ok('\''),
        "quot" => Ok('"'),
        _ => {
            let digits = name.strip_prefix('#').ok_or_else(bad)?;
            let code = match digits.strip_prefix(['x', 'X']) {
                Some(hex) => u32::from_str_radix(hex, 16),
                None => digits.parse(),
            }
            .map_err(|_| bad())?;
            char::from_u32(code).ok_or_else(bad)
        }
    }
}

fn push_text(stack: &mut [Element], text: &str) {
    if let Some(open) = stack.last_mut() {
        match open.children.last_mut() {
            Some(Node::Text(last)) => last.push_str(text),
            _ => open.children.push(Node::Text(text.to_owned())),
        }
    }
}

/// Parse a document and return its root element.
///
/// # Errors
///
/// Returns [`XmlError`] when the text is not well-formed XML or has no root.
pub fn parse(text: &str) -> Result<Element, XmlError> {
    let mut reader = Reader::from_str(text);
    let mut stack: Vec<Element> = Vec::new();
    let mut root = None;
    loop {
        let event = reader
            .read_event()
            .map_err(|error| XmlError(error.to_string()))?;
        match event {
            Event::Start(start) => stack.push(start_element(&start)?),
            Event::Empty(start) => close(&mut stack, &mut root, start_element(&start)?)?,
            Event::End(_) => {
                let element = stack
                    .pop()
                    .ok_or_else(|| XmlError("stray end tag".into()))?;
                close(&mut stack, &mut root, element)?;
            }
            Event::Text(content) => {
                let content = content
                    .decode()
                    .map_err(|error| XmlError(error.to_string()))?;
                push_text(&mut stack, &content);
            }
            Event::CData(content) => {
                let content = content
                    .decode()
                    .map_err(|error| XmlError(error.to_string()))?;
                push_text(&mut stack, &content);
            }
            Event::GeneralRef(name) => {
                let name = name.decode().map_err(|error| XmlError(error.to_string()))?;
                let mut buffer = [0; 4];
                push_text(&mut stack, reference(&name)?.encode_utf8(&mut buffer));
            }
            Event::Eof => break,
            Event::Decl(_) | Event::Comment(_) | Event::PI(_) | Event::DocType(_) => {}
        }
    }
    if !stack.is_empty() {
        return Err(XmlError("an element is not closed".into()));
    }
    root.ok_or_else(|| XmlError("the document has no root element".into()))
}

fn close(
    stack: &mut [Element],
    root: &mut Option<Element>,
    mut element: Element,
) -> Result<(), XmlError> {
    element
        .children
        .retain(|node| !matches!(node, Node::Text(text) if text.trim().is_empty()));
    match stack.last_mut() {
        Some(parent) => parent.children.push(Node::Element(element)),
        None if root.is_none() => *root = Some(element),
        None => return Err(XmlError("more than one root element".into())),
    }
    Ok(())
}

fn escape_into(out: &mut String, text: &str, attribute: bool) {
    for character in text.chars() {
        match character {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' if attribute => out.push_str("&quot;"),
            '\n' if attribute => out.push_str("&#10;"),
            '\r' if attribute => out.push_str("&#13;"),
            '\t' if attribute => out.push_str("&#9;"),
            other => out.push(other),
        }
    }
}

fn write_element(out: &mut String, element: &Element, depth: usize) {
    let indent = "  ".repeat(depth);
    out.push_str(&indent);
    out.push('<');
    out.push_str(&element.name);
    for (key, value) in &element.attrs {
        out.push(' ');
        out.push_str(key);
        out.push_str("=\"");
        escape_into(out, value, true);
        out.push('"');
    }
    if element.children.is_empty() {
        out.push_str("/>\n");
        return;
    }
    let only_text = element
        .children
        .iter()
        .all(|node| matches!(node, Node::Text(_)));
    if only_text {
        out.push('>');
        escape_into(out, &element.text(), false);
        out.push_str("</");
        out.push_str(&element.name);
        out.push_str(">\n");
        return;
    }
    out.push_str(">\n");
    for node in &element.children {
        match node {
            Node::Element(child) => write_element(out, child, depth + 1),
            Node::Text(text) => {
                out.push_str(&indent);
                out.push_str("  ");
                escape_into(out, text, false);
                out.push('\n');
            }
        }
    }
    out.push_str(&indent);
    out.push_str("</");
    out.push_str(&element.name);
    out.push_str(">\n");
}

/// Write an element tree as an indented document.
#[must_use]
pub fn write(root: &Element) -> String {
    let mut out = String::new();
    write_element(&mut out, root, 0);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_attributes_with_newlines_and_entities() {
        let root = Element::new("a")
            .with_attr("label", "x < y & \"z\"\nnext\ttab")
            .with_child(Element::new("b").with_attr("k", "v"));
        let text = write(&root);
        assert_eq!(parse(&text).unwrap(), root);
    }

    #[test]
    fn keeps_text_and_cdata_and_drops_comments() {
        let root = parse("<a><!-- c --><b>one &amp; two <![CDATA[<x>]]></b></a>").unwrap();
        assert_eq!(root.child("b").unwrap().text(), "one & two <x>");
        assert_eq!(parse(&write(&root)).unwrap(), root);
    }

    #[test]
    fn rejects_malformed_documents() {
        assert!(parse("<a><b></a>").is_err());
        assert!(parse("").is_err());
        assert!(parse("<a/><b/>").is_err());
        assert!(parse("<a>").is_err());
    }

    #[test]
    fn character_references_resolve() {
        let root = parse("<a>&#65;&#x42;</a>").unwrap();
        assert_eq!(root.text(), "AB");
        assert!(parse("<a>&nope;</a>").is_err());
    }
}
