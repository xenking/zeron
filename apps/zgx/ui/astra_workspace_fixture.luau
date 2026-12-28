local ds = require("@ds")
ds.setup()
local workspace = require("@app/astra_workspace")
local panel = ui.state("panel", "Files")
local owner = ui.state("owner", true)
local history = ui.state("history", false)
local showImage = ui.state("showImage", false)
local result = ui.state("result", "")
local opened = ui.state("opened", false)
local state = ui.computed(function()
  local w = {
    historical = history:get(), tree_revision = 1, document_revision = 1, git_revision = 1, comparison_revision = 1,
    local_owner = owner:get(), host = "fixture", cwd = "/workspace", session = "sample", can_browse = true,
    busy = false, notice = "", error = "", query = "", path = "a/b/file.rs", text = "fn sample() {}", image = "", editable = owner:get(),
    files = { { label = "a/b", path = "a/b", expanded = true, depth = 0, dir = true }, { label = "file.rs", path = "a/b/file.rs", depth = 1, dir = false } },
    branch = "feature/demo", head = "abc123", basis = "Index to checkout", diff = "diff --git a/f b/f\n@@ -1 +1 @@\n-before\n+after\n",
    changes = { { path = "modified.rs", status = " M", old_path = "", staged = false, unstaged = true } },
    terminal_open = opened:get(), terminal = if opened:get() then "shell ready" else "",
  }
  if showImage:get() then
    w.image = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII="
    w.path, w.document_revision, w.text, w.editable = "test.png", 2, "", false
  end
  return {token=if owner:get() then "local" else "remote", workspace = w}
end)
local function fire(name, item)
  result:set(item.action .. "/" .. item.value)
  if item.action == "terminal" then opened:set(true) end
end
return ui.column {
  w_full=true, h_full=true,
  ds.Text {function() return result:get() end},
  workspace(state,fire,panel),
}
