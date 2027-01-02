//! A transcript can inspect one turn without touching the checkout or the Git panel.
use super::*;

pub(super) fn install(host: &ScriptHost, app: &Rc<RefCell<Desktop>>) {
    let desk = Rc::downgrade(app);
    host.function("jcode.turn_diff", move |arg| {
        let (Some(desk), Some(Lua::Str(token)), Some(Lua::Str(id))) =
            (desk.upgrade(), arg.field("token"), arg.field("id"))
        else {
            return Lua::Nil;
        };
        let desk = desk.borrow();
        let tab = desk.tab();
        let chat = &tab.harness.view;
        if tab.token() != token.as_ref()
            || !chat.online
            || tab.managed
            || chat.session_id.as_deref() != Some(&tab.workspace.view.session)
            || !chat
                .rows
                .iter()
                .any(|row| row.id == id.as_ref() && row.role == "tool")
        {
            return Lua::Nil;
        }
        let receipts: Vec<_> = chat.rows.iter().map(|r| r.file_receipt()).collect();
        let rows = chat
            .rows
            .iter()
            .zip(&receipts)
            .map(|(r, receipt)| (r.id.as_str(), r.role.as_str(), receipt.as_str()));
        match tab.workspace.recorded_diff(id, rows) {
            Ok(result) => Lua::record([
                ("basis", Lua::from(result.basis.as_str())),
                ("diff", Lua::from(result.diff.as_str())),
            ]),
            Err(reason) => Lua::record([("error", Lua::from(reason.to_string().as_str()))]),
        }
    });
}
