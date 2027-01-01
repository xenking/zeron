-- Each subview owns transient editor state. Streaming chat and PTY updates
-- must not remount the editor or reset text, selection, folds or scroll.
local ds = require("@ds")
local FileTree = require("@ds/file_tree")
local CodeEditor = require("@ds/code_editor")
local Syntax = require("@ds/syntax")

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
	return table.concat({ w.host, w.session, w.cwd, tostring(w.draft), tostring(w.local_owner), tostring(w.context_only), tostring(w.can_browse), tostring(w.remote_git) }, "\0")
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
		return ui.div { p = "$space.2", hint(if w.query == "" then "No visible files" else "No matches") }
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
		if c.live() and current.document_revision == w.document_revision and current.path == w.path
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
		w_full = true, h_full = true, min_h = 0, gap = "$space.1",
		ui.row {
			w_full = true, items = "center", gap = "$zeron.space.tight", shrink = 0,
			ds.FadeText { w.path, grow = 1, min_w = 0, text_size = "$font.size.sm", color = "$text.primary" },
			if w.local_owner then button("Finder", function() c.send("reveal", w.path) end, "ghost") else nil,
			if w.editable then ui.show(c.dirty, button("Discard", function()
				if not c.live() or c.peek().path ~= w.path then return end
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
		w_full = true, h_full = true, gap = "$zeron.space.tight", min_h = 0,
		ui.row {
			w_full = true, items = "center", gap = "$zeron.space.tight", shrink = 0,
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

local diffContent = require("@app/screens/chat/turn_diff")

local function remoteChanges(w)
	return w.remote_git == "view" or w.remote_git == "index"
end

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
				items = "center", w_full = true, h = 28, gap = "$space.1", shrink = 0,
				ds.Text { if staged then "Index" else file.status, style = "mono", tone = "secondary", w = 42 },
				ui.button {
					label = "Compare " .. file.path, grow = 1, min_w = 0, h = 26, px = "$space.1", py = 0,
					rounded = "$radius.sm", bg = "#00000000", hover = { bg = "$hover" },
					on_click = function() c.send(view, file.path) end,
					ds.FadeText { label, grow = 1, text_size = "$font.size.sm", color = "$text.primary" },
				},
				if w.local_owner or w.remote_git == "index" then button(if staged then "Unstage" else "Stage", function() c.send(action, file.path) end, "ghost") else nil,
			}
		end
		if file.unstaged then table.insert(rows, side(false)) end
		if file.staged then table.insert(rows, side(true)) end
	end
	if #rows == 0 and w.git_revision > 0 and (not remoteChanges(w) or w.head ~= "") then
		table.insert(rows, hint(if remoteChanges(w) then "No visible changes" else "Working tree clean"))
	end
	return ui.scroll { w_full = true, h_full = true, ui.column { w_full = true, table.unpack(rows) } }
end

local function history(c)
	local w = c.peek()
	return ui.column {
		w_full = true, h_full = true, min_h = 0, gap = "$zeron.space.tight",
		ui.row {
			w_full = true, items = "center", gap = "$zeron.space.tight", shrink = 0,
			ds.Text { "Turn diff", style = "heading", grow = 1 },
			if w.local_owner or remoteChanges(w) then button("View checkout", function() c.send("git", "") end) else nil,
		},
		if w.basis ~= "" then hint(w.basis) else nil,
		if w.diff ~= "" then ui.column {
			w_full = true, grow = 1, min_h = 0, diffContent { raw = w.diff },
		} else nil,
	}
end

local function branches(c)
	local w = c.peek()
	if w.context_only or not (w.draft or w.local_owner) then
		return hint("Select the local working folder to switch branches.")
	end
	local requested = false
	ui.effect(function()
		if requested or c.panel:get() ~= "Branches" or c.view().busy then return end
		requested = true
		c.send("branches", "")
	end)
	return ui.column {
		w_full = true, h_full = true, min_h = 0, gap = "$space.2",
		ui.row {
			items = "center", shrink = 0, w_full = true, gap = "$space.1",
			ds.TextField { value = c.branchSearch, icon = "search", placeholder = "Search local branches",
				input_id = "branch-search", clearable = true, size = "sm", grow = 1 },
			button("Refresh", function() c.send("branches", "") end, "ghost", "branches-refresh"),
		},
		ui.presence(function()
			return tostring(c.view().git_revision) .. "/" .. c.branchSearch:get()
		end, function()
			local now = c.peek()
			local rows = {}
			if now.branch ~= "" then
				table.insert(rows, ui.row {
					w_full = true, items = "center", gap = "$space.2", p = "$space.2",
					rounded = "$radius.sm", bg = "$hover",
					ds.Icon { name = "git-branch", size = 15 },
					ds.Text { now.branch, style = "body", weight = "$font.weight.semibold", grow = 1, min_w = 0, wrap = true },
					ds.Text { "Current", style = "caption", tone = "secondary" },
				})
				if #now.changes > 0 then
					table.insert(rows, hint("Local changes carry over. Git will stop if a file would be overwritten."))
				end
				table.insert(rows, hint("Switching affects all chats in this working folder."))
			end
			local query = string.lower(c.branchSearch:peek())
			local count = 0
			for _, branch in ipairs(now.branches or {}) do
				if branch ~= now.branch and string.find(string.lower(branch), query, 1, true) then
					if count == 100 then
						table.insert(rows, hint("Search to narrow the branch list."))
						break
					end
					count += 1
					table.insert(rows, ui.row {
						w_full = true, items = "center", gap = "$space.2", px = "$space.2", py = "$space.1",
						ds.Icon { name = "git-branch", size = 15, color = "$text.secondary" },
						ds.Text { branch, style = "body", grow = 1, min_w = 0, wrap = true },
						button("Switch", function() c.send("switch_branch", branch, now) end, "secondary", "branch-switch-" .. count),
					})
				end
			end
			if count == 0 and now.branch ~= "" then
				table.insert(rows, hint(if query == "" then "No other local branches" else "No matching branches"))
			end
			return ui.scroll { w_full = true, h_full = true, ui.column {
				w_full = true, gap = "$space.2", table.unpack(rows),
			} }
		end, fill),
	}
end

local function git(c)
	local w = c.peek()
	if not (w.draft or w.local_owner or w.context_only or remoteChanges(w)) then
		return hint("Git changes unavailable on this host.")
	end
	-- A file read or save may own the workspace when Git first opens.
	local requested = false
	ui.effect(function()
		if requested or c.panel:get() ~= "Git" then return end
		local current = c.view()
		if not current.busy and (current.draft or (current.git_revision == 0 and current.basis == "" and current.error == "")) then
			requested = true
			c.send("git", "")
		end
	end)
	return ui.column {
		h_full = true, w_full = true, min_h = 0, gap = "$zeron.space.tight",
		ui.row {
			w_full = true, shrink = 0, items = "center", gap = "$space.1",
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
				w_full = true, h_full = true, gap = "$zeron.space.tight", min_h = 0,
				hint(c.peek().basis),
				ui.column { w_full = true, grow = 1, min_h = 0, diffContent { raw = c.peek().diff } },
			}
		end, { w_full = true, min_h = 0, grow = 3, basis = 0 }),
	}
end

local function terminal(c)
	if not c.peek().local_owner then return hint("Terminal is available only to a verified local owner.") end
	return ui.presence(function() return if c.view().terminal_open then "open" else "closed" end, function(key)
		if key == "closed" then
			return ui.row {
				w_full = true, items = "center", gap = "$zeron.space.tight",
				button("Start terminal", function() c.send("terminal", "") end, "primary", "astra-terminal-start"),
				ds.Text { "Local shell", style = "caption", tone = "tertiary" },
			}
		end
		return ui.column {
			w_full = true, h_full = true, min_h = 0, gap = "$space.2",
			ui.host_view {
				name = "jcode-terminal", id = "astra-terminal-surface",
				w_full = true, grow = 1, min_h = 0, overflow = "hidden",
			},
			button("Close shell", function() c.send("close_terminal", "") end),
		}
	end, fill)
end

local workspace = ui.component(function(props)
	local state, panel = props.state, props.panel
	local token = state:peek().token
	local function view() return state:get().workspace end
	local function peek() return state:peek().workspace end
	local binding = scope(peek())
	-- A context folder shares the chat token and may use the same relative
	-- file names. Never replace the working folder's draft cache on a switch.
	local cache = drafts[token] or {}
	drafts[token] = cache
	local filesByPath = cache[binding] or {}
	if peek().local_owner then cache[binding] = filesByPath end
	local function live()
		return state:peek().token == token and scope(peek()) == binding and drafts[token] == cache
	end
	local initial, warning = restore(filesByPath, peek())
	local function send(action, value, snapshot)
		if not live() then return end
		local current = peek()
		local arg = { action = action, value = value, root = current.cwd }
		if action == "switch_branch" then
			if current.busy or current.git_revision ~= snapshot.git_revision then return end
			arg.branch, arg.head = snapshot.branch, snapshot.head
		elseif action == "save" then
			arg.path, arg.revision = current.path, current.document_revision
		end
		props.fire("workspace", arg)
	end
	local c = {
		view = view, peek = peek, panel = panel, live = live, send = send, files = filesByPath,
		text = ui.use_state(initial), active = ui.use_state(peek().path),
		branchSearch = ui.use_state(""), search = ui.use_state(peek().query), warning = ui.use_state(warning),
		folds = ui.use_state({}), offset = ui.use_state(0),
	}
	c.dirty = function() return view().editable and view().text ~= c.text:get() end
	local doc, path, base = peek().document_revision, peek().path, peek().text
	ui.effect(function()
		local w = view()
		if not live() then return end
		local value = c.text:get()
		if w.document_revision ~= doc or w.path ~= path or w.text ~= base then
			doc, path, base = w.document_revision, w.path, w.text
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
		id = "astra-workspace", w_full = true, h_full = true, min_w = 0, min_h = 0, gap = "$space.2", p = "$zeron.space.snug",
		overflow = "hidden", bg = "$surface.base",
		ui.row {
			w_full = true, items = "center", gap = "$zeron.space.tight", shrink = 0,
			ds.Segmented {
				value = panel, fill = true, label = "Workspace panel",
				options = { { value = "Files", label = "Files" }, { value = "Git", label = "Git" },
					if (peek().draft or peek().local_owner) and not peek().context_only then { value = "Branches", label = "Branches" } else nil,
					if peek().local_owner and not peek().context_only then { value = "Terminal", label = "Terminal" } else nil },
			},
		},
		ui.row {
			w_full = true, items = "center", gap = "$zeron.space.tight", shrink = 0,
			ds.FadeText { function() return (if view().context_only then "Context · Read only" else view().host) .. "  ·  " .. view().cwd end,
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
			if not peek().draft and peek().session == "" then return hint("Attach a session to view its workspace.") end
			if name == "Files" then return files(c) end
			if name == "Git" then return git(c) end
			if name == "Branches" then return branches(c) end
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
