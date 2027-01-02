//! The Press publishes Markdown posts and HTML pages. Read them as text.
//! Links are view destinations only. A document never supplies a transport URL.
use html5ever::tokenizer::{
    BufferQueue, CharacterTokens, EndTag, StartTag, TagToken, Token, TokenSink, TokenSinkResult,
    Tokenizer,
};
use pulldown_cmark::{Event, Parser, Tag, TagEnd};
use serde_json::{Value, json};
use std::cell::RefCell;
use url::Url;

#[derive(Default)]
struct Body {
    text: String,
    links: Vec<Value>,
    skip: Option<String>,
    anchor: Option<(usize, String)>,
}

impl Body {
    fn text(&mut self, words: &str) {
        for part in words.split_inclusive(char::is_whitespace) {
            if self.text.len() >= 96 * 1024 {
                break;
            }
            if !part.trim().is_empty() {
                self.text.push_str(part.trim())
            }
            if part.ends_with(char::is_whitespace) && !self.text.ends_with(['\n', ' ']) {
                self.text.push(' ')
            }
        }
    }
    fn line(&mut self) {
        if !self.text.ends_with('\n') {
            self.text.push('\n')
        }
    }
    fn start(&mut self, href: &str) {
        if href.starts_with('/')
            && !href.starts_with("//")
            && !href.contains('\\')
            && href.len() < 1024
            && self.links.len() < 24
        {
            self.anchor = Some((self.text.len(), href.to_owned()));
        }
    }
    fn close(&mut self) {
        let Some((at, to)) = self.anchor.take() else {
            return;
        };
        let text = self.text[at..].trim();
        if let Some(value) = internal(&to, text)
            && !self.links.contains(&value)
        {
            self.links.push(value)
        }
    }
    fn finish(self) -> Value {
        let mut s = self
            .text
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty() && !self.links.iter().any(|a| a["label"] == *l))
            .collect::<Vec<_>>()
            .join("\n\n");
        let cut = s.len() > 64000;
        if cut {
            s.truncate(s.floor_char_boundary(64000))
        }
        json!({"text":s,"links":self.links,"truncated":cut})
    }
}

fn internal(to: &str, label: &str) -> Option<Value> {
    let url = Url::parse(&format!("http://studio{to}")).ok()?;
    if url.host_str() != Some("studio") {
        return None;
    }
    let mut page = String::new();
    let mut reference = Value::Null;
    let path = url.path();
    if path == "/needs" || path.starts_with("/needs/") {
        page.push_str("Inbox");
        if let Some((_, v)) = url.query_pairs().find(|(k, _)| k == "ref")
            && v.len() <= 168
            && v.bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        {
            reference = json!(v);
        }
    } else if let Some(rel) = path.strip_prefix("/files/") {
        let (root, file) = rel.split_once('/')?;
        if !root.is_empty()
            && !file.is_empty()
            && !path.contains('%')
            && !to.contains("..")
            && !file.starts_with('/')
        {
            page.push_str("Files");
            reference = json!({"root":root,"path":file});
        }
    } else {
        page.push_str(match path.split('/').nth(1)? {
            "work" => "Work",
            "agents" => "Agents",
            "people" => "People",
            "files" => "Files",
            _ => return None,
        })
    }
    if page.is_empty() {
        return None;
    }
    Some(
        json!({"page":page,"ref":reference,"label":if label.is_empty(){page.as_str()} else {&label[..label.floor_char_boundary(96.min(label.len()))]}}),
    )
}

#[derive(Default)]
struct Reader(RefCell<Body>);
impl TokenSink for Reader {
    type Handle = ();
    fn process_token(&self, t: Token, _: u64) -> TokenSinkResult<()> {
        let mut b = self.0.borrow_mut();
        match t {
            TagToken(tag) => {
                let name: &str = &tag.name;
                if let Some(s) = &b.skip {
                    if tag.kind == EndTag && name == s {
                        b.skip = None
                    }
                } else if tag.kind == StartTag
                    && matches!(
                        name,
                        "head"
                            | "script"
                            | "style"
                            | "template"
                            | "noscript"
                            | "iframe"
                            | "svg"
                            | "object"
                    )
                {
                    if !tag.self_closing {
                        b.skip = Some(name.into())
                    }
                } else if matches!(
                    name,
                    "p" | "li"
                        | "article"
                        | "section"
                        | "br"
                        | "header"
                        | "div"
                        | "h1"
                        | "h2"
                        | "h3"
                        | "h4"
                        | "tr"
                ) {
                    b.line();
                } else if name == "a" {
                    if tag.kind == EndTag {
                        b.close()
                    } else if let Some(attr) = tag.attrs.iter().find(|a| &*a.name.local == "href") {
                        b.start(&attr.value)
                    }
                }
            }
            CharacterTokens(s) if b.skip.is_none() => b.text(&s),
            _ => {}
        }
        TokenSinkResult::Continue
    }
}
pub(super) fn page(html: &str) -> Value {
    let q = BufferQueue::default();
    q.push_back(html.into());
    let t = Tokenizer::new(Reader::default(), Default::default());
    let _ = t.feed(&q);
    t.end();
    t.sink.0.into_inner().finish()
}

pub(in crate::desktop) fn post(source: &str) -> Value {
    let mut b = Body::default();
    for ev in Parser::new(source) {
        match ev {
            Event::Text(s) | Event::Code(s) => b.text(&s),
            Event::Start(Tag::Link { dest_url, .. }) => b.start(&dest_url),
            Event::End(TagEnd::Link) => b.close(),
            Event::SoftBreak
            | Event::HardBreak
            | Event::End(TagEnd::Paragraph | TagEnd::Heading(_) | TagEnd::Item) => b.line(),
            _ => {}
        }
    }
    b.finish()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn press_keeps_text_and_local_links_only() {
        let r = page(
            r#"<html><head><style>.private{}</style></head><body><script>denied()</script><p>A &amp; B</p><a href="/needs?ref=R-104">Check</a><a href="https://example.invalid">External</a><img src="file:///private"></body></html>"#,
        );
        assert_eq!(r["text"], "A & B\n\nCheckExternal");
        assert_eq!(r["links"].as_array().unwrap().len(), 1);
        assert_eq!(r["links"][0]["ref"], "R-104");
        let r = post(
            "**Release** [check](/files/work/review/note.md) [reject](//other.invalid/needs) [ignore](file:///foo)",
        );
        assert_eq!(r["links"].as_array().unwrap().len(), 1);
        assert_eq!(r["links"][0]["ref"]["path"], "review/note.md");
    }
}
