-- One header per Zeron pane. The current working directory belongs to
-- Jcode. Choosing a Git view must never change the agent's directory.
local ds = require("@ds")
local Dropdown = require("@ds/dropdown")
local Tooltip = require("@ds/tooltip")
local roles = require("@app/screens/shell/roles")
local markers = require("@app/screens/chat/markers")
local desktop = ui.shared("astra", {})
local panel = ui.shared("astra.panel", "")

local function count(n)
	local num = tostring(n or 0)
	return (string.reverse((string.gsub(string.reverse(num), "(%d%d%d)", "%1,"))):gsub("^,", ""))
end

local function totals(root)
	return "+" .. count(root.added) .. "  −" .. count(root.removed)
end

local function git_label(root)
	if not root or not root.git then return "" end
	local branch = if root.branch and root.branch ~= "" then root.branch else "Detached"
	local head = string.sub(root.head or "", 1, 10)
	return if head == "" then branch else branch .. " · " .. head
end

local function header(peer, active)
	local ref = ui.ref()
	local function width() return ref.width or 0 end
	local function compact() return width() < 605 end
	local function pair() return width() >= 850 end
	local function bound()
		local s = desktop:get()
		return if peer then (s.peers or {})[peer] or {} else s
	end
	local function folders() return bound().folders or {} end
	local function roots() return folders().roots or {} end
	local function title()
		local s = desktop:get()
		local j = if peer then bound().view or {} else s.j
		if j and j.status == "Connecting" then return "Connecting…" end
		if j and j.status == "Recovering" then return "Reconnecting…" end
		local pane = peer or s.pane
		for _, tab in ipairs(s.tabs or {}) do
			if tab.pane == pane and pane then
				if not tab.online and (tab.existing or tab.session) then return "Offline" end
				if tab.existing and not tab.session then return "Connecting…" end
				if not tab.session then return "New chat" end
				local name = roles.tab_title(tab)
				if name ~= "" and name ~= tab.session then return name end
			end
		end
		for _, row in ipairs(j.catalog or {}) do
			if row.id == j.session_id and row.title and row.title ~= "" then return row.title end
		end
		return if j.session_id then "Chat" else "New chat"
	end
	local function request(action, path, expected)
		local s = desktop:peek()
		if peer or not s.token or (expected and s.token ~= expected) then return false end
		if s.managed or (not s.j.online and not s.new_draft) then return false end
		ui.invoke("astra", { token = s.token, op = "folders", arg = { action = action, value = path } })
		return true
	end
	local pending
	local remote = ui.use_state(false)
	local address = ui.use_state("")
	local remoteToken
	local function matches(s, path)
		local w = s.workspace
		return w and w.can_browse and w.cwd == path and not s.managed
			and ((w.draft and s.new_draft) or (not w.draft and w.session == s.j.session_id and s.j.online))
	end
	ui.effect(function()
		local s = desktop:get()
		if remote:peek() and (remoteToken ~= s.token or (not s.j.online and not s.new_draft)) then remote:set(false) end
		local job = pending
		if not job then return end
		pending = nil
		if s.token == job.token and matches(s, job.path) then panel:set(job.view) end
	end)
	local function open(root, view, token)
		local s = desktop:peek()
		if peer or not root or not root.can_browse or (token and s.token ~= token) then return end
		pending = nil
		if matches(s, root.path) then
			panel:set(view)
		elseif request("select", root.path, token) then
			-- A rejected or stale selection must never open another folder's files.
			pending = { token = s.token, path = root.path, view = view }
		end
	end
	local function shift(expected)
		local s = desktop:peek()
		if peer or (expected and expected ~= s.token) then return end
		if folders().can_switch then
			request("switch", nil, expected)
		elseif folders().remote_switch then
			remoteToken = s.token
			local r = roots()[1]
			address:set(if r then r.path else "")
			remote:set(true)
		end
	end
	if not peer then
		local add = ui.shared("jcode.add_project", "")
		ui.effect(function()
			local token = add:get()
			-- The unsplit page remains mounted behind a focused split.
			if token == "" or (active and not active()) then return end
			add:set("")
			shift(token)
		end)
	end
	local function remote_dialog()
		return ds.Dialog {
			open = remote, title = "Choose a folder on this host", size = "sm",
			confirm = { label = "Open", disabled = function()
				local path = address:get()
				return string.sub(path, 1, 1) ~= "/" or string.find(path, "%c") ~= nil
			end, on_click = function()
				if folders().remote_switch then request("switch", address:peek(), remoteToken) end
			end },
			ds.TextField { input_id = "remote-folder-path", label = "Remote folder", value = address,
				placeholder = "/path/to/project", select_on_focus = true, w_full = true },
		}
	end
	local function title_node()
		local hovered = ui.use_state(false)
		local function hover(value) hovered:set(value) end
		local function can_rename()
			local s = desktop:get()
			return not peer and not s.managed and not s.new_draft and s.j.online and not s.j.read_only and s.j.session_id ~= nil
		end
		local function room()
			return ui.raw(if compact() then math.max(10, width() - 24) else math.min(width() * 0.24, 295), "room for repository actions")
		end
		local function caption()
			return ds.FadeText { title, min_w = 0, scroll_hover = hovered, text_size = "$font.size.sm",
				weight = "$font.weight.semibold", color = "$text.primary" }
		end
		return ui.presence(function() return if can_rename() then desktop:get().token else "label" end, function(mode)
			if mode == "label" then
				return ui.row { min_w = 0, h = 26, px = "$space.1", items = "center", max_w = room,
					tooltip = Tooltip.of(title), on_hover = hover, caption() }
			end
			local menu = ui.use_state(false)
			return require("@ds/context_menu") {
				open = menu, label = "Chat actions", min_w = 0, max_w = room,
				items = function()
					if not can_rename() or mode ~= desktop:peek().token then return nil end
					return require("@app/screens/shell/sidebar").session_menu(desktop:peek().j.session_id)
				end,
				ui.button {
					id = "chat-header-title", label = title, tooltip = Tooltip.of(title), on_hover = hover,
					h = 26, px = "$space.2", py = 0, direction = "row", gap = "$space.1",
					min_w = 0, max_w = room, bg = "#00000000", hover = { bg = "$hover" }, rounded = "$radius.full",
					items = "center", cursor = "pointer", on_click = function()
						if can_rename() and mode == desktop:peek().token then menu:toggle() end
					end, caption(), ds.Icon { name = "alt-arrow-down", size = 13, color = "$text.secondary" },
				},
			}
		end)
	end

	local function folder_menu(index)
		-- A collapsed +N menu can inspect any additional root, even before
		-- the first prompt. A menu opened on a different tab is never live.
		local more = index == 0
		local selected = ui.use_state(nil)
		local token, path
		local function entry()
			if not more then return roots()[index] end
			for i, root in ipairs(roots()) do
				if i > 1 and root.path == selected:get() then return root end
			end
			return roots()[if pair() then 3 else 2]
		end
		local function current()
			local root = entry()
			if token == desktop:peek().token and root and root.path == path then return root end
			return nil
		end
		local function show(field)
			return function()
				local root = entry()
				return root ~= nil and root[field] ~= nil and root[field] ~= "" and root[field] ~= false
			end
		end
		local function hint()
			local root = entry()
			if not root then return "Choose a working folder" end
			if more then return "Context folders" end
			local where = root.path or root.name or ""
			return (if index == 1 then "Working folder" else "Context folder") .. " · " .. where .. (if root.git then " · " .. git_label(root) else "")
		end
		local function label()
			local root = entry()
			if more then return "+" .. tostring(math.max(0, #roots() - (if pair() then 2 else 1))) end
			if not root then return "No project" end
			local branch = root.branch or ""
			if branch == "" and root.head_only then branch = string.sub(root.head or "", 1, 8) end
			local suffix = if (width() > 680 or root.head_only) and branch ~= "" then "  /  " .. branch else ""
			return (root.name or "Folder") .. suffix
		end
		local function info(key)
			return function()
				local root = entry()
				return if root then root[key] or "" else ""
			end
		end
		local actions = {
			{ icon = "folder-with-files", label = "Open files", shown = show("can_browse"),
				on_click = function() open(current(), "Files", token) end },
			{ icon = "file-diff", label = function()
				local root = entry()
				return if root and not root.head_only then "Changes   " .. totals(root) else "Changes"
			end, shown = function()
				local r = entry()
				local access = (bound().workspace or {}).remote_git
				return r and r.git and r.can_browse and (not r.head_only or access == "view" or access == "index")
			end,
				on_click = function() open(current(), "Git", token) end },
			{ icon = "git-branch", label = "Switch branch…", shown = function()
				local r = entry()
				return index == 1 and folders().local_checkout == true and r and r.git and r.can_browse
			end, on_click = function() open(current(), "Branches", token) end },
			{ icon = "plus", label = "New chat in this project", shown = function()
				local r = entry()
				return r and r.available and not peer and not bound().managed
			end, on_click = function()
				local r = current()
				if r and r.available then require("@app/screens/shell/route").new_chat(r.path) end
			end },
			{ icon = "copy", label = "Copy project path", shown = show("path"),
				on_click = function() local r = current() if r and r.path then ui.clipboard.write(r.path) end end },
			{ icon = "copy", label = "Copy branch", shown = show("branch"),
				on_click = function() local r = current() if r and r.branch then ui.clipboard.write(r.branch) end end },
			{ icon = "folder", label = function()
				return if desktop:get().j.session_id then "Open another folder in a new chat…" else "Switch working folder…"
			end, shown = function() return index == 1 and (folders().can_switch or folders().remote_switch) end,
				on_click = function() if current() then shift(token) end end },
			{ icon = "minus", label = "Remove from context", shown = function() return index ~= 1 and folders().can_remove end,
				on_click = function() local r = current() if r then request("remove", r.path, token) end end },
		}
		return Dropdown {
			value = selected, search = false, width = 320, label = if index == 1 then "Project and branch" else "Context folder",
			list_when = function() return more end, keep_open = more,
			on_open = function()
				token = desktop:peek().token
				local root = entry()
				path = if root then root.path else nil
				if root and (root.git or folders().remote_switch) then request("refresh", root.path, token) end
			end,
			items = function()
				local items = {}
				if more then
					for i, r in ipairs(roots()) do
						if i > (if pair() then 2 else 1) then
							table.insert(items, { value = r.path, label = r.name, icon = "folder", hint = r.branch })
						end
					end
				end
				return items
			end,
			on_choose = function(value) selected:set(value) path = value end,
			head = ui.column {
				w_full = true, px = "$space.2", py = "$zeron.space.tight", gap = "$space.1",
				ds.Text { if index == 1 then "Working folder" else "Context folder", style = "caption", tone = "secondary" },
				ds.Text { info("path"), style = "body", weight = "$font.weight.medium", wrap = true },
				ui.show(show("git"), ds.Text { function() return git_label(entry()) end, style = "caption", tone = "secondary", truncate = true }),
				ui.show(show("subject"), ds.Text { info("subject"), style = "caption", truncate = true }),
				ui.show(show("author"), ds.Text { function() local r = entry() return if r then (r.author or "") .. "  " .. (r.time or "") else "" end, style = "caption", tone = "secondary", truncate = true }),
				ui.show(function() local r = entry() return r and r.available == false end,
					ds.Text { "Folder unavailable", style = "caption", tone = "danger" }),
			},
			actions = actions,
			trigger = function(menu)
				return ui.button {
					id = if peer then nil elseif more then "context-folders" elseif index == 1 then "jcode-project" else "context-folder",
					h = 26, min_w = 29, max_w = function()
						local root = entry()
						if root and root.head_only then
							return ui.raw(math.min(width() * 0.56, 315), "one remote working folder and its branch")
						end
						return ui.raw(if more then 50 else math.max(75, math.min(width() * 0.26, 265)), "the chat header folder name")
					end,
					px = "$space.1", py = 0, gap = "$space.1", items = "center", rounded = "$radius.sm", label = hint, tooltip = Tooltip.of(hint),
					color = "$text.secondary", bg = function() return if menu.open:get() then "$hover" else "#00000000" end,
					hover = { bg = "$hover", color = "$text.primary" },
					on_click = function()
						if peer then return end
						if not entry() then shift() else menu.toggle() end
					end,
					if not more then ds.Icon { name = if index == 1 then "folder" else "folder-with-files", size = 14 } else nil,
					ui.text { label, min_w = 0, truncate = true, text_size = "$font.size.sm", weight = "$font.weight.medium" },
				}
			end,
		}
	end


	local function changes()
		local token
		return Dropdown {
			value = ui.use_state(nil), search = false, label = "Changes by folder", width = 305,
			head = ds.Text { function() return "Changes  ·  " .. totals(folders()) end,
				style = "body", weight = "$font.weight.semibold", px = 6, py = 6 },
			on_open = function()
				token = desktop:peek().token
				request("refresh", nil, token)
			end,
			items = function()
				local items = {}
				for _, root in ipairs(roots()) do
					if root.git then
						table.insert(items, {
							value = root.path, label = root.name, icon = "folder", tag = totals(root),
							description = if root.can_browse then git_label(root) else "File review unavailable",
							disabled = not root.can_browse,
						})
					end
				end
				return items
			end,
			on_choose = function(value)
				for _, root in ipairs(roots()) do
					if root.path == value then open(root, "Git", token) return end
				end
			end,
			trigger = function(menu)
				return ui.button {
					id = if peer then nil else "jcode-changes", h = 26, shrink = 0, px = "$space.1", py = 0,
					gap = "$space.1", items = "center", rounded = "$radius.sm", label = "Changes by folder",
					tooltip = Tooltip.of(function()
						local f = folders()
						return (if f.partial then "Partial diff" else "Changes") .. " · " .. totals(f)
							.. (if (f.untracked or 0) > 0 then " · " .. count(f.untracked) .. " untracked" else "")
					end),
					bg = function() return if menu.open:get() then "$hover" else "#00000000" end,
					hover = { bg = "$hover" },
					on_click = function()
						local only = roots()[1]
						if #roots() == 1 and only and only.can_browse then open(only, "Git") else menu.toggle() end
					end,
					ui.text { function() return (if folders().partial then "~+" else "+") .. count(folders().added) end, color = "$zeron.diff.added", text_size = "$font.size.xs", tabular = true },
					ui.text { function() return "−" .. count(folders().removed) end, color = "$zeron.diff.removed", text_size = "$font.size.xs", tabular = true },
				}
			end,
		}
	end
	local function tools()
		return ui.row {
			items = "center", gap = "$space.1", shrink = 0,
			if not peer then require("@app/screens/shell/agent_controls").badge() else nil,
			if not peer then require("@app/screens/chat/trace/view").entry() else nil,
			ui.show(function() return width() >= 650 end, function() return markers.display_mode(peer) end),
			ui.show(function() local r = roots()[1] return r and r.can_browse and width() >= 490 end, function()
				return ds.IconButton { id = if not peer then "header-files" else nil, icon = "folder-with-files",
					label = "Files", tooltip = "Files", tone = "bar", w = 26, h = 26,
					on_click = function() open(roots()[1], "Files") end }
			end),
			ui.show(function()
				local s = desktop:get()
				local r = roots()[1]
				return not peer and r and r.can_browse and not s.workspace.draft and (s.workspace.local_owner or s.workspace.context_only) and width() >= 490
			end, function()
				return ds.IconButton { id = "header-terminal", icon = "terminal", label = "Terminal", tooltip = "Terminal",
					tone = "bar", w = 26, h = 26, on_click = function() open(roots()[1], "Terminal") end }
			end),
		}
	end
	return ui.column {
		id = if peer then "peer-header-" .. peer else "jcode-header", ref = ref,
		shrink = 0, w_full = true, min_w = 0, overflow = "hidden", pt = "$space.1",
		ui.show(compact, function()
			return ui.row { w_full = true, gap = "$space.1", px = "$space.2", h = 25, items = "center", title_node() }
		end),
		ui.row {
			w_full = true, min_w = 0, px = "$space.2", gap = "$zeron.space.hair", items = "center",
			h = function() return if compact() then 28 else 32 end,
			ui.show(function() return not compact() end, function()
				return ui.row { items = "center", min_w = 0, gap = "$space.1",
					title_node(), ui.div { w = 1, h = 14, mr = "$space.1", bg = "$border" } }
			end),
			ui.show(function()
				local r = roots()[1]
				return (r and r.path and r.path ~= "") or folders().can_switch or folders().remote_switch
			end, function() return folder_menu(1) end),
			ui.show(function() return pair() and #roots() > 1 end, function() return folder_menu(2) end),
			ui.show(function() return #roots() > (if pair() then 2 else 1) end, function() return folder_menu(0) end),
			ui.show(function() return folders().git == true end, changes),
			ui.show(function() return folders().can_add == true and #roots() > 0 end, function()
				return ds.IconButton { id = if not peer then "add-context" else nil,
					icon = "add-folder", label = "Add context folder", tooltip = "Add folder to this chat",
					tone = "bar", w = 26, h = 26, on_click = function() request("add") end }
			end),
			ui.div { grow = 1, min_w = 0 },
			tools(),
		},
		ui.div { mt = "$space.1", h = 1, w_full = true, bg = "$zeron.inset.edge" },
		if not peer then ui.show(function() return remote:get() and remoteToken == desktop:get().token end, remote_dialog) else nil,
	}
end

return header
