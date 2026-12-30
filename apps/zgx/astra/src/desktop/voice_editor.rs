//! Project provisional words into the same native text run as the caret.
//! A preedit changes neither the bound draft nor its undo stack. Never
//! overwrite a real input method, even if it starts in the same editor.
use std::{cell::RefCell, rc::Rc};
use zgx::widgets::{EditorHandle, Ui};
use zgx_script::{ScriptHost, Value};

struct Preview {
    id: String,
    editor: EditorHandle,
    words: String,
}

impl Preview {
    fn owns_mark(&self) -> bool {
        self.editor
            .editor
            .borrow()
            .preedit()
            .is_some_and(|p| !self.words.is_empty() && p.text == self.words)
    }

    fn clear(&mut self) {
        if self.owns_mark() {
            self.editor.cancel_composition();
        }
        self.words.clear();
    }
}

pub(crate) fn install(host: &ScriptHost, ui: &Ui) {
    let ui = ui.downgrade();
    let composing = ui.clone();
    let window = ui.clone();
    host.function("jcode.voice_caret", move |_| {
        let Some(editor) = window.upgrade().and_then(|ui| ui.focused_editor()) else {
            return Value::Nil;
        };
        let Some(view) = editor.view_area() else {
            return Value::Nil;
        };
        // Follow ZGX's actual shaped run, including IME, scrolling and wraps.
        // With a suffix, leave it readable and put the bars after the line.
        let mut edge = editor.input_method_area();
        let (start, end) = editor.selection();
        let model = editor.editor.borrow();
        if start.max(end) < model.len() || model.preedit().is_none() && start != end {
            let len = match model.preedit() {
                Some(mark) => model.len() - start.abs_diff(end) + mark.text.len(),
                None => model.len(),
            };
            let Some(last) = editor.text_area(len..len) else {
                return Value::Nil;
            };
            if (last.y - edge.y).abs() > edge.height * 0.5 {
                return Value::Nil;
            }
            edge = last;
        }
        Value::record([
            ("x", Value::from((edge.x + edge.width - view.x) as f64)),
            (
                "y",
                Value::from((edge.y + edge.height * 0.5 - view.y) as f64),
            ),
        ])
    });
    let preview = RefCell::new(None::<Preview>);
    host.function("jcode.voice_editor", move |arg| {
        let (Some(Value::Str(id)), Some(Value::Str(action))) =
            (arg.field("id"), arg.field("action"))
        else {
            return Value::Bool(false);
        };
        let focus = ui.upgrade().and_then(|ui| ui.focused_editor());
        let mut owner = preview.borrow_mut();
        if action.as_ref() == "begin" {
            if let Some(mut old) = owner.take() {
                old.clear();
            }
            let Some(editor) = focus else {
                return Value::Bool(false);
            };
            if editor.is_read_only() || editor.editor.borrow().preedit().is_some() {
                return Value::Bool(false);
            }
            *owner = Some(Preview {
                id: id.to_string(),
                editor,
                words: String::new(),
            });
            return Value::Bool(true);
        }
        let Some(current) = owner.as_mut().filter(|p| p.id == id.as_ref()) else {
            return Value::Bool(false);
        };
        if action.as_ref() == "end" {
            current.clear();
            *owner = None;
            return Value::Bool(true);
        }
        let Some(Value::Str(words)) = arg.field("words") else {
            return Value::Bool(false);
        };
        if !focus.is_some_and(|f| Rc::ptr_eq(&f.editor, &current.editor.editor))
            || current.editor.is_read_only()
            || (current.editor.editor.borrow().preedit().is_some() && !current.owns_mark())
        {
            current.clear();
            return Value::Bool(false);
        }
        if words.is_empty() {
            current.clear();
        } else if current.words != words.as_ref() || !current.owns_mark() {
            let end = words.len();
            current
                .editor
                .set_composition(&words, Some((end, end)), &[]);
            current.words = words.to_string();
        }
        Value::Bool(true)
    });
    host.function("jcode.composing", move |_| {
        Value::Bool(
            composing
                .upgrade()
                .and_then(|ui| ui.focused_editor())
                .is_some_and(|e| e.editor.borrow().preedit().is_some()),
        )
    });
}
