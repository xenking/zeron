-- Each subview owns transient editor state. Streaming chat and PTY updates
-- must not remount the editor or reset text, selection, folds or scroll.
local ds = require("@ds")
local FileTree = require("@ds/file_tree")
local CodeEditor = require("@ds/code_editor")
local Syntax = require("@ds/syntax")
local Git = require("@ds/git")

-- The module outlives panel mounts. File text stays in this window's Lua
-- heap, never in ui.persist, the chat draft, or host state. A tab's token
-- rotates on reconnect. The host lists live tokens even for background tabs.
local drafts = {}
local desktop = ui.shared("astra", {})
ui.effect(function()
	local tokens = desktop:get().workspace_tokens
	if not tokens then return end
	local live = {}
	for _, token in tokens do live[token] = true end
	for token in drafts do
		if not live[token] then drafts[token] = nil end
	end
end)

local function scope(w)
	return table.concat({ w.host, w.session, w.cwd, tostring(w.local_owner), tostring(w.can_browse) }, "\0")
end

local conflict = "File changed since this draft. Copy your edits or discard them to load the new version."
local function restore(files, w)
	local draft = files[w.path]
	if not w.editable or not draft or draft.text == w.text then
		files[w.path] = nil
		return w.text, ""
	end
	if draft.saving == w.text then
		draft.base, draft.saving = w.text, nil
	end
	return draft.text, if draft.base ~= w.text then conflict else ""
end

local fill = { w_full = true, grow = 1, min_h = 0, min_w = 0 }
local function button(label, click, tone, id)
	return ds.Button { label, id = id, tone = tone or "secondary", size = "xs", on_click = click }
end

local function hint(text)
	return ds.Text { text, w_full = true, style = "caption", tone = "secondary", wrap = true }
end

local function fileTree(c)
	local w = c.peek()
	local model = FileTree.model(w.host, w.cwd)
	local parents, expanded = {}, {}
	for _, row in w.files do
		local index = FileTree.add(model, parents[row.depth] or 0, row.label, row.dir)
		if row.dir then
			parents[row.depth + 1] = index
			model.nodes[index].loaded = row.expanded
			if row.expanded then table.insert(expanded, row.path) end
		end
	end
	FileTree.finish(model)
	if #w.files == 0 then
		return ui.div { p = 8, hint(if w.query == "" then "No visible files" else "No matches") }
	end
	c.folds:set(expanded)
	return FileTree {
		id = "astra-tree", model = model, search = false, folds = c.folds, offset = c.offset,
		active = c.active, w_full = true, h_full = true,
		on_expand = function(path)
			if not c.peek().busy then c.send("toggle", path) end
		end,
		on_open = function(path)
			c.send("open", path)
		end,
		on_reveal = if w.local_owner then function(path) c.send("reveal", path) end else nil,
	}
end

local picture = ui.component(function(props)
	local bitmap = ui.use_state(nil)
	local failed = ui.use_state(false)
	local payload = string.match(props.image, "^data:image/[%w]+;base64,(.+)$")
	if not payload then return hint("Unsupported image") end
	ui.decode_image(payload):after(function(decoded)
		bitmap:set(decoded)
	end, function()
		failed:set(true)
	end)
	return ui.column {
		w_full = true, grow = 1, min_h = 0,
		ui.show(failed, hint("Image could not be decoded.")),
		ui.image { id = "astra-image", src = bitmap, label = props.path, fit = "contain", w_full = true, grow = 1, min_h = 0 },
	}
end)

local function editor(c)
	local w = c.peek()
	local function save(value)
		local current = c.peek()
		if current.document_revision == w.document_revision and current.path == w.path
			and current.editable and not current.busy and value ~= current.text then
			local draft = c.files[w.path]
			if draft and draft.base ~= current.text then
				c.warning:set(conflict)
				return
			end
			c.files[w.path] = { base = current.text, text = value, saving = value }
			c.warning:set("")
			c.send("save", value)
		end
	end
	local body = if w.image ~= "" then picture { image = w.image, path = w.path } else CodeEditor {
		value = c.text, language = Syntax.language(w.path), label = w.path,
		readonly = not w.editable, on_save = save, line_numbers = true, status = false,
		wrap = true, grow = 1, min_h = 0, w_full = true,
	}
	return ui.column {
		w_full = true, h_full = true, min_h = 0, gap = 5,
		ui.row {
			w_full = true, items = "center", gap = 6, shrink = 0,
			ds.FadeText { w.path, grow = 1, min_w = 0, text_size = "$font.size.sm", color = "$text.primary" },
			if w.local_owner then button("Finder", function() c.send("reveal", w.path) end, "ghost") else nil,
			if w.editable then ui.show(c.dirty, button("Discard", function()
				c.files[w.path] = nil
				c.text:set(c.peek().text)
				c.warning:set("")
			end, "ghost", "astra-discard")) else nil,
			if w.editable then button("Save", function() save(c.text:peek()) end, "primary", "astra-save")
				else ds.Text { "Read only", style = "caption", tone = "tertiary" },
		},
		ui.show(function() return c.warning:get() ~= "" end, hint(function() return c.warning:get() end)),
		body,
	}
end

local function files(c)
	local w = c.peek()
	if not w.can_browse then return hint("Files are unavailable for this attachment.") end
	if w.tree_revision == 0 and not w.busy then
		ui.after(0, function()
			if c.panel:peek() == "Files" and not c.peek().busy then c.send("files", "") end
		end)
	end
	return ui.column {
		w_full = true, h_full = true, gap = 6, min_h = 0,
		ui.row {
			w_full = true, items = "center", gap = 6, shrink = 0,
			ds.TextField {
				value = c.search, icon = "search", placeholder = "Search file paths", clearable = true,
				size = "sm", grow = 1, on_commit = function(value) c.send("files", value) end,
			},
			button("Refresh", function() c.send("files", c.search:peek()) end, "ghost", "astra-files-refresh"),
		},
		ui.column {
			w_full = true, grow = 1, basis = 0, min_h = 70,
			ui.presence(function() return tostring(c.view().tree_revision) end,
				function() return fileTree(c) end, fill),
		},
		ui.presence(function()
			local current = c.view()
			return if current.path ~= "" then tostring(current.document_revision) else nil
		end, function() return editor(c) end, { w_full = true, grow = 2, min_h = 0, basis = 0 }),
	}
end

local diffContent = ui.component(function(props)
	local raw = props.raw
	if raw == "" then return hint("No changes in this comparison.") end
	if #raw > 24000 or select(2, string.gsub(raw, "\n", "")) > 240 then
		return CodeEditor {
			value = ui.use_state(raw), label = "Unified diff", readonly = true, status = false,
			line_numbers = false, wrap = true, h_full = true, w_full = true,
		}
	end
	local rows, hunk = {}, {}
	local function flush()
		for _, line in Git.parse(hunk) do
			table.insert(rows, if line.kind == "hunk" then Git.hunk_row(line)
				else Git.DiffLine { line = line, narrow = true, wrap = true })
		end
		hunk = {}
	end
	for line in string.gmatch(raw, "([^\n]*)\n?") do
		if string.sub(line, 1, 5) == "diff " then flush() end
		if #hunk > 0 or string.sub(line, 1, 3) == "@@ " then
			table.insert(hunk, line)
		elseif line ~= "" then
			table.insert(rows, ds.Text { line, style = "mono", tone = "secondary", w_full = true, wrap = true })
		end
	end
	flush()
	return ui.scroll { w_full = true, h_full = true, ui.column { w_full = true, table.unpack(rows) } }
end)

local function gitList(c)
	local w = c.peek()
	local rows = {}
	for i, file in w.changes do
		if i > 300 then
			table.insert(rows, hint("Showing the first 300 paths."))
			break
		end
		local label = if file.old_path ~= "" then file.old_path .. " → " .. file.path else file.path
		local function side(staged)
			local view = if staged then "staged" else "diff"
			local action = if staged then "unstage" else "stage"
			return ui.row {
				items = "center", w_full = true, h = 28, gap = 4, shrink = 0,
				ds.Text { if staged then "Index" else file.status, style = "mono", tone = "secondary", w = 42 },
				ui.button {
					label = "Compare " .. file.path, grow = 1, min_w = 0, h = 26, px = 4, py = 0,
					rounded = "$radius.sm", bg = "#00000000", hover = { bg = "$hover" },
					on_click = function() c.send(view, file.path) end,
					ds.FadeText { label, grow = 1, text_size = "$font.size.sm", color = "$text.primary" },
				},
				button(if staged then "Unstage" else "Stage", function() c.send(action, file.path) end, "ghost"),
			}
		end
		if file.unstaged then table.insert(rows, side(false)) end
		if file.staged then table.insert(rows, side(true)) end
	end
	if #rows == 0 and w.git_revision > 0 then table.insert(rows, hint("Working tree clean")) end
	return ui.scroll { w_full = true, h_full = true, ui.column { w_full = true, table.unpack(rows) } }
end

local function history(c)
	local w = c.peek()
	return ui.column {
		w_full = true, h_full = true, min_h = 0, gap = 6,
		ui.row {
			w_full = true, items = "center", gap = 6, shrink = 0,
			ds.Text { "Turn diff", style = "heading", grow = 1 },
			if w.local_owner then button("View checkout", function() c.send("git", "") end) else nil,
		},
		if w.basis ~= "" then hint(w.basis) else nil,
		if w.diff ~= "" then ui.column {
			w_full = true, grow = 1, min_h = 0, diffContent { raw = w.diff },
		} else nil,
	}
end

local function git(c)
	local w = c.peek()
	if not w.local_owner then return hint("Git requires a verified local checkout.") end
	if w.git_revision == 0 and w.basis == "" and not w.busy and w.error == "" then
		ui.after(0, function()
			local current = c.peek()
			if c.panel:peek() == "Git" and not current.busy and current.basis == "" and current.error == "" then
				c.send("git", "")
			end
		end)
	end
	return ui.column {
		h_full = true, w_full = true, min_h = 0, gap = 6,
		ui.row {
			w_full = true, shrink = 0, items = "center", gap = 4,
			ds.FadeText { function()
				local now = c.view()
				return now.branch .. "  " .. string.sub(now.head, 1, 8)
			end, grow = 1, text_size = "$font.size.sm", color = "$text.primary" },
			button("Working", function() c.send("diff", "") end),
			button("Staged", function() c.send("staged", "") end),
			button("Refresh", function() c.send("git", "") end, "ghost", "astra-git-refresh"),
		},
		ui.column {
			w_full = true, min_h = 50, grow = 1, basis = 0,
			ui.presence(function() return tostring(c.view().git_revision) end,
				function() return gitList(c) end, fill),
		},
		ui.presence(function()
			local now = c.view()
			return if now.basis ~= "" then tostring(now.comparison_revision) else nil
		end, function()
			return ui.column {
				w_full = true, h_full = true, gap = 6, min_h = 0,
				hint(c.peek().basis),
				ui.column { w_full = true, grow = 1, min_h = 0, diffContent { raw = c.peek().diff } },
			}
		end, { w_full = true, min_h = 0, grow = 3, basis = 0 }),
	}
end

local function terminal(c)
	if not c.peek().local_owner then return hint("Terminal is available only to a verified local owner.") end
	return ui.column {
		w_full = true, h_full = true, min_h = 0, gap = 8,
		ui.presence(function() return if c.view().terminal_open then "open" else "closed" end, function(key)
			if key == "closed" then
				return ui.row {
					w_full = true, items = "center", gap = 6,
					button("Start terminal", function() c.send("terminal", "") end, "primary", "astra-terminal-start"),
					ds.Text { "Local shell", style = "caption", tone = "tertiary" },
				}
			end
			return ui.row {
				w_full = true, items = "center", gap = 6,
				ds.Text { "Local shell", grow = 1, style = "caption", tone = "secondary" },
				button("Interrupt", function() c.send("interrupt", "") end),
				button("Close shell", function() c.send("close_terminal", "") end),
			}
		end, { w_full = true }),
		ui.scroll {
			w_full = true, grow = 1, min_h = 0,
			ds.Text { function() return c.view().terminal end, style = "mono", w_full = true, wrap = true },
		},
		ui.show(function() return c.view().terminal_open end, ds.TextField {
			value = c.command, placeholder = "Shell command", w_full = true,
			on_commit = function(line)
				if c.peek().terminal_open then
					c.send("input", line)
					c.command:set("")
				end
			end,
		}),
	}
end

local workspace = ui.component(function(props)
	local state, panel = props.state, props.panel
	local token = state:peek().token
	local function view() return state:get().workspace end
	local function peek() return state:peek().workspace end
	local binding = scope(peek())
	local cache = drafts[token]
	if not cache or cache.binding ~= binding then
		cache = { binding = binding, files = {} }
		drafts[token] = cache
	end
	local filesByPath = cache.files
	local initial, warning = restore(filesByPath, peek())
	local function send(action, value)
		if state:peek().token == token and scope(peek()) == binding then
			props.fire("workspace", { action = action, value = value })
		end
	end
	local c = {
		view = view, peek = peek, panel = panel, send = send, files = filesByPath,
		text = ui.use_state(initial), active = ui.use_state(peek().path),
		search = ui.use_state(peek().query), warning = ui.use_state(warning),
		folds = ui.use_state({}), offset = ui.use_state(0), command = ui.use_state(""),
	}
	c.dirty = function() return view().editable and view().text ~= c.text:get() end
	local doc, path = peek().document_revision, peek().path
	ui.effect(function()
		local w = view()
		if state:peek().token ~= token or scope(w) ~= binding or drafts[token] ~= cache then return end
		local value = c.text:get()
		if w.document_revision ~= doc or w.path ~= path then
			doc, path = w.document_revision, w.path
			local restored, reason = restore(filesByPath, w)
			c.text:set(restored)
			c.active:set(w.path)
			c.warning:set(reason)
		elseif not w.editable or value == w.text then
			filesByPath[path] = nil
			c.warning:set("")
		else
			local draft = filesByPath[path] or { base = w.text }
			if draft.saving == w.text then
				-- The save may finish while further keystrokes are pending.
				draft.base, draft.saving = w.text, nil
			end
			draft.text = value
			filesByPath[path] = draft
			c.warning:set(if draft.base == w.text then "" else conflict)
		end
	end)
	local previous = c.search:peek()
	ui.effect(function()
		local query = c.search:get()
		if previous == query then return end
		previous = query
		ui.after(180, function()
			if c.search:peek() == query and panel:peek() == "Files" then send("files", query) end
		end)
	end)
	return ui.column {
		id = "astra-workspace", w_full = true, h_full = true, min_w = 0, min_h = 0, gap = 8, p = 10,
		overflow = "hidden", bg = "$surface.base",
		ui.row {
			w_full = true, items = "center", gap = 6, shrink = 0,
			ds.Segmented {
				value = panel, fill = true, label = "Workspace panel",
				options = { { value = "Files", label = "Files" }, { value = "Git", label = "Git" },
					{ value = "Terminal", label = "Terminal" } },
			},
		},
		ui.row {
			w_full = true, items = "center", gap = 6, shrink = 0,
			ds.FadeText { function() return view().host .. "  ·  " .. view().cwd end,
				grow = 1, text_size = "$font.size.sm", color = "$text.secondary" },
		},
		ui.show(function() return view().error ~= "" end, ds.Text {
			function() return view().error end, style = "caption", tone = "danger", wrap = true, w_full = true,
		}),
		ui.show(function() return view().busy or view().notice ~= "" end,
			hint(function() return if view().busy then "Loading…" else view().notice end)),
		ui.presence(function()
			local w = view()
			if panel:get() == "Git" and w.historical then return "turn" .. tostring(w.comparison_revision) end
			return panel:get()
		end, function(name)
			if peek().session == "" then return hint("Attach a session to view its workspace.") end
			if name == "Files" then return files(c) end
			if name == "Git" then return git(c) end
			if string.sub(name, 1, 4) == "turn" then return history(c) end
			if name == "Terminal" then return terminal(c) end
			return ui.div {}
		end, fill),
	}
end)

return function(state, fire, panel)
	return ui.presence(function()
		local s = state:get()
		local w = s.workspace
		return tostring(s.token) .. "\0" .. scope(w)
	end, function()
		return workspace { state = state, panel = panel, fire = fire }
	end, fill)
end
