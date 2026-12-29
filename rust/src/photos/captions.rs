//! Public text from the primary image only. Keep packet bytes borrowed for
//! the duration of inspection and parse at most one JPEG segment.
use roxmltree::{Document, ParsingOptions};

const XMP: &[u8] = b"http://ns.adobe.com/xap/1.0/\0";
const PHOTOSHOP: &[u8] = b"Photoshop 3.0\0";
const RDF: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#";
const DC: &str = "http://purl.org/dc/elements/1.1/";
const XML: &str = "http://www.w3.org/XML/1998/namespace";
const TITLE_BYTES: usize = 256;
const DESCRIPTION_BYTES: usize = 2048;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Captions {
    pub title: Option<String>,
    pub description: Option<String>,
}

#[derive(Default)]
pub(super) struct Packets<'a> {
    xmp: Option<&'a [u8]>,
    photoshop: Option<&'a [u8]>,
}

impl<'a> Packets<'a> {
    pub fn record(&mut self, marker: u8, body: &'a [u8]) {
        let (slot, data) = match marker {
            0xe1 if body.starts_with(XMP) => (&mut self.xmp, &body[XMP.len()..]),
            0xed if body.starts_with(PHOTOSHOP) => (&mut self.photoshop, &body[PHOTOSHOP.len()..]),
            _ => return,
        };
        // Ambiguous or split packets aren't supported.
        *slot = Some(if slot.is_some() { &[] } else { data });
    }

    pub fn parse(self, has_xmp: bool) -> Captions {
        // Inspection recognises XMP even when the identifier is damaged.
        // In that case never resurrect text from an older IPTC copy.
        if has_xmp {
            self.xmp.and_then(xmp)
        } else {
            self.photoshop.and_then(photoshop)
        }
        .unwrap_or_default()
    }
}

fn clean(value: &str, limit: usize) -> Option<String> {
    if value.len() > limit
        || value.chars().any(|c| {
            (c.is_control() && !matches!(c, '\r' | '\n' | '\t'))
                || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
    {
        return None;
    }
    let value = value.split_whitespace().collect::<Vec<_>>().join(" ");
    (!value.is_empty()).then_some(value)
}

fn only<T>(mut items: impl Iterator<Item = T>) -> Option<T> {
    let first = items.next()?;
    items.next().is_none().then_some(first)
}

fn xmp(packet: &[u8]) -> Option<Captions> {
    let xml = std::str::from_utf8(packet).ok()?;
    // Namespace bindings can be inherited across many elements. Bound
    // declarations as well as the node count and single-segment input.
    if xml.matches("xmlns").nth(128).is_some() {
        return None;
    }
    let options = ParsingOptions {
        allow_dtd: false,
        nodes_limit: 2048,
        entity_resolver: None,
    };
    let doc = Document::parse_with_options(xml, options).ok()?;
    let root = doc.root_element();
    let rdf = if root.has_tag_name(("adobe:ns:meta/", "xmpmeta")) {
        only(root.children().filter(roxmltree::Node::is_element))?
    } else {
        root
    };
    if !rdf.has_tag_name((RDF, "RDF")) {
        return None;
    }
    // Only an explicitly empty RDF subject identifies the primary image.
    // A base URI on this node or an ancestor changes what that empty URI means.
    let field = |name, limit| {
        let fields = rdf
            .children()
            .filter(|n| {
                n.has_tag_name((RDF, "Description"))
                    && n.attribute((RDF, "about")) == Some("")
                    && n.attributes().all(|a| match a.name() {
                        "about" => a.namespace() == Some(RDF),
                        "nodeID" | "ID" => false,
                        _ => true,
                    })
                    && !n.ancestors().any(|a| a.has_attribute((XML, "base")))
            })
            .flat_map(|n| n.children())
            .filter(|n| n.has_tag_name((DC, name)));
        let property = only(fields)?;
        let value = match property.first_element_child() {
            None => property,
            Some(alt) if alt.has_tag_name((RDF, "Alt")) && alt.next_sibling_element().is_none() => {
                only(alt.children().filter(|n| {
                    n.has_tag_name((RDF, "li")) && n.attribute((XML, "lang")) == Some("x-default")
                }))?
            }
            _ => return None,
        };
        if !value.children().all(|n| n.is_text())
            || value.has_attribute((RDF, "resource"))
            || value.has_attribute((RDF, "parseType"))
        {
            return None;
        }
        clean(value.text()?, limit)
    };
    Some(Captions {
        title: field("title", TITLE_BYTES),
        description: field("description", DESCRIPTION_BYTES),
    })
}

// Photoshop image resources have an even-padded Pascal name and separately
// padded data. Only resource 0x0404 carries the IPTC Information Interchange Model.
fn photoshop(mut bytes: &[u8]) -> Option<Captions> {
    let mut iim = None;
    while !bytes.is_empty() {
        let (id, named) = bytes.strip_prefix(b"8BIM")?.split_first_chunk::<2>()?;
        let name_len = 1 + usize::from(*named.first()?);
        let (size, data) = named
            .get(name_len.next_multiple_of(2)..)?
            .split_first_chunk()?;
        let (body, rest) = data.split_at_checked(u32::from_be_bytes(*size) as usize)?;
        bytes = rest.get(body.len() % 2..)?;
        if id == &[4, 4] && iim.replace(body).is_some() {
            return None;
        }
    }
    iptc(iim?)
}

fn iptc(mut bytes: &[u8]) -> Option<Captions> {
    let mut title = None;
    let mut description = None;
    while !bytes.is_empty() {
        let (&[record, tag, hi, lo], data) = bytes.strip_prefix(&[0x1c])?.split_first_chunk()?;
        let len = u16::from_be_bytes([hi, lo]);
        if len >= 0x8000 {
            return None; // Extended-length datasets aren't needed for these fields.
        }
        let (value, rest) = data.split_at_checked(usize::from(len))?;
        bytes = rest;
        let slot = match (record, tag) {
            (1, 90) if value != b"\x1b%G" => return None,
            (2, 5) => &mut title,
            (2, 120) => &mut description,
            _ => continue,
        };
        if slot.replace(value).is_some() {
            return None;
        }
    }
    Some(Captions {
        title: title.and_then(|v| clean(std::str::from_utf8(v).ok()?, TITLE_BYTES)),
        description: description
            .and_then(|v| clean(std::str::from_utf8(v).ok()?, DESCRIPTION_BYTES)),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unrelated_subjects_cannot_supply_missing_fields() {
        let packet = |base: &str, subject: &str| {
            let xml = format!(
                r#"<x:xmpmeta xmlns:x="adobe:ns:meta/" {base}>
                  <rdf:RDF xmlns:rdf="{RDF}" xmlns:dc="{DC}">
                    <rdf:Description rdf:about=""><dc:title>Public</dc:title></rdf:Description>
                    <rdf:Description {subject}><dc:description>PRIVATE</dc:description></rdf:Description>
                  </rdf:RDF>
                </x:xmpmeta>"#
            );
            xmp(xml.as_bytes()).expect("valid XML")
        };
        for subject in [
            r#"about="urn:other""#,
            r#"rdf:about="" about="urn:other""#,
            r#"xml:base="https://example.invalid/other" rdf:about="""#,
            r#"rdf:nodeID="other""#,
            "",
        ] {
            let result = packet("", subject);
            assert_eq!(result.title.as_deref(), Some("Public"));
            assert_eq!(result.description, None);
        }
        assert_eq!(
            packet(
                r#"xml:base="https://example.invalid/other""#,
                r#"rdf:about="""#
            ),
            Captions::default()
        );
    }
}
