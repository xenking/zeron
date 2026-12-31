//! Turn a completed Jcode document into inert Zeron report elements. No URL,
//! markup, script, style or applet action is forwarded to the renderer.
use super::{Row, View, sdk};
use html5ever::tokenizer::{
    BufferQueue, CharacterTokens, EndTag, StartTag, TagToken, Token, TokenSink, TokenSinkResult,
    Tokenizer, states::RawKind,
};
use sdk::api::inline_html::{Document, NAME, RECEIPT, completed_call};
use serde::{Deserialize, Serialize, Serializer};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{cell::RefCell, sync::Arc};

#[derive(Clone)]
pub(super) struct Report(Arc<Value>);

impl Serialize for Report {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.0.as_ref().serialize(serializer)
    }
}

// Keep the original JSON fragments on the worker until ToolDone. Shared
// snapshots for both the focused chat and split panes must never expose
// partial markup through the generic tool's Show arguments disclosure.
pub(super) fn visible_detail<S: Serializer>(detail: &Value, out: S) -> Result<S::Ok, S::Error> {
    if detail["name"] == NAME
        && let Some(fields) = detail.as_object()
    {
        return out.collect_map(fields.iter().filter(|(key, _)| key.as_str() != "input"));
    }
    detail.serialize(out)
}

impl Row {
    pub(super) fn html_call(&self) -> Option<&str> {
        if self.detail["name"] != NAME && self.detail["tool"]["name"] != NAME {
            return None;
        }
        self.trace_call_id()
    }
}

pub(super) fn live(session: &str, row: &Row) -> Option<Report> {
    let d = &row.detail;
    if d["complete"] != true
        || d["failed"] == true
        || !d["error"].is_null()
        || !d["memory"].is_null()
        || !d["receipts"].is_null()
        || row.text.trim() != RECEIPT
    {
        return None;
    }
    let doc = Document::parse(d["input"].as_str()?)?;
    report(session, row.html_call()?, doc, &[])
}

pub(super) fn saved(view: &View, message: &sdk::HistoryMessage) -> Option<Report> {
    let call = completed_call(message)?;
    if call.is_error
        || call.ask.is_some()
        || call.codemode.is_some()
        || message.memory.is_some()
        || message.ask.is_some()
    {
        return None;
    }
    let doc = Document::deserialize(&call.input).ok()?;
    doc.validate().ok()?;
    report(view.session_id.as_deref()?, &call.id, doc, &view.rows)
}

fn report(session: &str, call: &str, doc: Document, previous: &[Row]) -> Option<Report> {
    if session.trim().is_empty() || !crate::trace::valid_id(call) || call.trim().is_empty() {
        return None;
    }
    // History may move a call and replace its row ID. Retain both the native
    // view key and the parsed document only while the source still matches.
    let identity = serde_json::to_vec(&(session, call, &doc)).ok()?;
    let id = format!("html-{:x}", Sha256::digest(identity));
    if let Some(old) = previous
        .iter()
        .filter_map(|r| r.html_report.as_ref())
        .find(|r| r.0["id"] == id)
    {
        return Some(old.clone());
    }
    let nodes = render(&doc.html)?;
    let title: String = doc.title.trim().chars().take(192).collect();
    Some(Report(Arc::new(json!({
        "id":id, "revision":"1", "session":session, "title":title,
        "view":{"kind":"card","children":nodes}
    }))))
}

// Match the native report's node and cell budgets. The SDK separately
// bounds the entire HTML source to 256 KiB. Never mount a partial report.
#[derive(Default)]
struct Body {
    nodes: Vec<Value>,
    text: String,
    style: &'static str,
    skip: Option<String>,
    table: Option<Table>,
    cells: usize,
    invalid: bool,
}

#[derive(Default)]
struct Table {
    rows: Vec<Vec<String>>,
    header: bool,
    in_cell: bool,
}

fn words(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

impl Body {
    fn flush(&mut self) {
        let text = std::mem::take(&mut self.text);
        let style = std::mem::take(&mut self.style);
        if text.trim().is_empty() {
            return;
        }
        self.nodes.push(match style {
            "code" => json!({"kind":"code","text":text}),
            "bullet" => json!({"kind":"text","text":format!("• {}", words(&text))}),
            _ => json!({"kind":"text","text":words(&text),"style":style}),
        });
    }

    fn table_tag(&mut self, name: &str, start: bool) {
        let table = self.table.as_mut().unwrap();
        if !matches!(name, "tr" | "th" | "td" | "table") {
            if name == "br" {
                self.text.push(' ');
            }
            return;
        }
        if table.in_cell {
            let row = table.rows.last_mut().unwrap();
            row.push(words(&self.text));
            self.cells += 1;
            self.invalid = self.cells > 512 || row.len() > 16;
            table.in_cell = false;
        }
        self.text.clear();
        match (name, start) {
            ("tr", true) => {
                if table.rows.last().is_none_or(|row| !row.is_empty()) {
                    table.rows.push(vec![]);
                }
            }
            ("th" | "td", true) => {
                if table.rows.is_empty() {
                    table.rows.push(vec![]);
                }
                table.header |= name == "th" && table.rows.len() == 1;
                table.in_cell = true;
            }
            ("table", true) => self.invalid = true,
            ("table", false) => {
                let Table {
                    mut rows, header, ..
                } = self.table.take().unwrap();
                rows.retain(|r| !r.is_empty());
                let width = rows.iter().map(Vec::len).max().unwrap_or(0);
                if width == 0 || !rows.iter().flatten().any(|v| !v.is_empty()) {
                    return;
                }
                if rows.iter().any(|r| r.len() != width) {
                    self.invalid = true;
                    return;
                }
                let columns = if header {
                    rows.remove(0)
                } else {
                    vec![String::new(); width]
                };
                self.nodes
                    .push(json!({"kind":"table","columns":columns,"rows":rows}));
            }
            _ => {}
        }
    }

    fn tag(&mut self, name: &str, start: bool) {
        if self.table.is_some() {
            return self.table_tag(name, start);
        }
        match name {
            "table" if start => {
                self.flush();
                self.table = Some(Table::default());
            }
            "pre" => {
                self.flush();
                if start {
                    self.style = "code";
                }
            }
            _ if self.style == "code" => {}
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "dt" => {
                self.flush();
                if start {
                    self.style = "heading";
                }
            }
            "hr" if start => {
                self.flush();
                self.nodes.push(json!({"kind":"divider"}));
            }
            "li" => {
                self.flush();
                if start {
                    self.style = "bullet";
                }
            }
            "p" | "article" | "section" | "header" | "footer" | "div" | "dd" | "blockquote"
            | "br" | "ol" | "ul" => self.flush(),
            _ => {}
        }
    }
}

#[derive(Default)]
struct Reader(RefCell<Body>);

impl TokenSink for Reader {
    type Handle = ();
    fn process_token(&self, token: Token, _: u64) -> TokenSinkResult<()> {
        let mut b = self.0.borrow_mut();
        if b.invalid || b.nodes.len() > 256 {
            return TokenSinkResult::Continue;
        }
        match token {
            CharacterTokens(s) if b.skip.is_none() => b.text.push_str(&s),
            TagToken(tag) => {
                let name: &str = &tag.name;
                if let Some(skip) = &b.skip {
                    if tag.kind == EndTag && name == skip {
                        b.skip = None;
                    }
                } else if tag.kind == StartTag
                    && matches!(
                        name,
                        "head"
                            | "script"
                            | "style"
                            | "title"
                            | "template"
                            | "iframe"
                            | "object"
                            | "svg"
                            | "canvas"
                            | "form"
                            | "button"
                            | "textarea"
                            | "select"
                            | "video"
                            | "audio"
                    )
                {
                    if !tag.self_closing || matches!(name, "script" | "style") {
                        b.skip = Some(name.into());
                    }
                } else {
                    b.tag(name, tag.kind == StartTag);
                }
                if tag.kind == StartTag && matches!(name, "script" | "style") {
                    return TokenSinkResult::RawData(if name == "script" {
                        RawKind::ScriptData
                    } else {
                        RawKind::Rawtext
                    });
                }
            }
            _ => {}
        }
        TokenSinkResult::Continue
    }
}

fn render(html: &str) -> Option<Vec<Value>> {
    let q = BufferQueue::default();
    q.push_back(html.into());
    let tokenizer = Tokenizer::new(Reader::default(), Default::default());
    let _ = tokenizer.feed(&q);
    tokenizer.end();
    let mut body = tokenizer.sink.0.into_inner();
    body.flush();
    (!body.invalid
        && body.table.is_none()
        && body.nodes.len() <= 256
        && body.nodes.iter().any(|n| n["kind"] != "divider"))
    .then_some(body.nodes)
}

#[cfg(test)]
mod tests;
