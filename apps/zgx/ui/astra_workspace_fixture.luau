local ds = require("@ds")
ds.setup()
local workspace = require("@app/astra_workspace")
local panel = ui.state("panel", "Files")
local owner = ui.state("owner", true)
local generation = ui.state("generation", "1")
local history = ui.state("history", false)
local folder = ui.state("folder", "/workspace")
local context = ui.state("context", false)
local disk = ui.state("disk", "fn sample() {}")
local showImage = ui.state("showImage", false)
local result = ui.state("result", "")
local opened = ui.state("opened", false)
local pending = ui.state("pending", "loaded")
local state = ui.computed(function()
  local w = {
    historical = history:get(), tree_revision = 1, document_revision = 1, git_revision = 1, comparison_revision = 1,
    local_owner = owner:get() and not context:get(), context_only = context:get(), host = "fixture", cwd = folder:get(), session = "sample", can_browse = true,
    busy = false, notice = "", error = "", query = "", path = "a/b/file.rs", text = disk:get(), image = "", editable = owner:get() and not context:get(),
    files = { { label = "a/b", path = "a/b", expanded = true, depth = 0, dir = true }, { label = "file.rs", path = "a/b/file.rs", depth = 1, dir = false } },
    branch = "feature/demo", head = "abc123", basis = "Index to checkout", diff = "diff --git a/f b/f\n@@ -1 +1 @@\n-before\n+after\n",
    changes = { { path = "modified.rs", status = " M", old_path = "", staged = false, unstaged = true } },
    terminal_open = opened:get(), terminal = if opened:get() then "shell ready" else "",
  }
  if pending:get() ~= "loaded" then
    w.git_revision, w.basis, w.diff, w.changes = 0, "", "", {}
    w.busy = pending:get() == "saving"
  end
  if showImage:get() then
    w.image = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII="
    w.path, w.document_revision, w.text, w.editable = "test.png", 2, "", false
  end
  local id = if owner:get() then "local" else "remote"
  return {id=id, bookmark_key=id, token=id .. generation:get(), workspace = w}
end)
local function fire(name, item)
  result:set(item.action .. "/" .. item.value .. "@" .. tostring(item.root) .. ":" .. tostring(item.path) .. "#" .. tostring(item.revision))
  if item.action == "terminal" then opened:set(true) end
end
return ui.column {
  w_full=true, h_full=true,
  ds.Text {function() return result:get() end},
  workspace(state,fire,panel),
}
