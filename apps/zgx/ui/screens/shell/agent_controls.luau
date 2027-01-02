-- Grants live on the verified session. Only approved local preferences are
-- mirrored to workspace.json and bound to the existing Zeron settings.
local ds = require("@ds")
local route = require("@app/screens/shell/route")
local prefs = require("@app/screens/settings/prefs")
local state = ui.shared("astra", {})
local panel = ui.shared("astra.panel", "")
local M = {}
local function data() return state:get().ade or {} end
local function send(action, args, token)
	local payload = args or {}
	payload.action = action
	ui.invoke("astra", { token = token or state:peek().token, op = "ade", arg = payload })
end
local function open() route.settings("agent-controls") end
local function follow()
	local s = state:peek()
	if s.ade and s.ade.granted then send("follow", {enabled = not s.ade.follow}) end
end

function M.badge()
	return ui.show(function() return data().granted == true end, function()
		return ui.row { items = "center", gap = "$zeron.space.hair",
			ds.IconButton { id = "agent-access", icon = "shield-check", label = "Agent controls",
				tooltip = "Agent controls", w = 24, h = 24, tone = "bar", on_click = open },
			ui.show(function() return data().access ~= "suggest" end, function()
				return ds.Button { function() return if data().follow then "Following" else "Follow" end,
					id = "agent-follow", size = "sm", tone = "ghost", on_click = follow }
			end),
		}
	end)
end

function M.offer()
	return ui.presence(function()
		local p = data().pending
		return if p then p.id else nil
	end, function(id)
		local token = state:peek().token
		local suggestion = data().pending
		return ui.row { id = "agent-offer", w_full = true, gap = "$space.2", px = "$space.3", py = "$space.1",
			bg = "$zeron.tone.accent.wash", items = "center", min_w = 0,
			ds.Icon { name = "magic-stick", size = 14, color = "$zeron.tone.accent.ink" },
			ui.text { "Jcode  ·  " .. suggestion.label, text_size = "$font.size.sm", literal = true,
				color = "$text.primary", min_w = 0, grow = 1, truncate = true },
			ds.Button { if suggestion.preferences then "Review" else "Show me", size = "sm", tone = "secondary",
				id = "agent-show", on_click = function()
					if suggestion.preferences then open() else send("show",{id=id},token) end
				end },
			ds.IconButton { id = "agent-dismiss", icon = "close", label = "Dismiss suggestion", tone = "quiet", size = "sm",
				on_click = function() send("dismiss",{id=id},token) end },
		}
	end,{w_full=true})
end

local choices = {
	{ id = "agent-off", value = "off", label = "Off", description = "Ignore Desktop requests from this session." },
	{ id = "agent-suggest", value = "suggest", label = "Suggest", description = "Show suggestions in chat. You choose what to open." },
	{ id = "agent-navigate", value = "navigation", label = "Navigate and present", description = "Follow a file, a line range, a message, a trace or an interactive report." },
	{ id = "agent-full", value = "full", label = "Control workspace", description = "Also open panels, fill an empty draft and propose settings changes." },
}
local function access()
	local token = state:peek().token
	local initial = data().access or "off"
	local selected = ui.use_state(initial)
	local function apply(value) send("access",{value=value},token) end
	return ds.Settings.Group {
		ui.column { w_full = true, p = "$space.3", gap = "$space.3",
			ds.RadioGroup { value = selected, options = choices, label = "Workspace access" },
			ui.row { w_full = true, items = "center", gap = "$space.2", flex_wrap = true,
				if initial ~= "off" then ds.Button { "Revoke access", id = "agent-revoke", size = "sm",
					tone = "ghost", on_click = function() apply("off") end } else nil,
				ui.div { grow = 1 },
				ui.show(function() return selected:get() ~= initial and selected:get() ~= "off" end, function()
					return ds.Button { "Allow for this session", id = "agent-grant", size = "sm", on_click = function() apply(selected:peek()) end }
				end),
				ui.show(function() return selected:get() == initial end, function()
					return ds.Text { if initial == "off" then "No access" else "This session only", tone = "secondary", style = "caption" }
				end),
			},
		},
		if initial == "navigation" or initial == "full" then ds.Settings.Row {
			label = "Follow this chat", description = "Pause to review each location before opening it.",
			control = ds.Button { function() return if data().follow then "Pause" else "Follow" end, id="agent-pause",
				size="sm", tone="secondary", on_click=follow }
		} else nil,
	}
end

local names = {
	accent = "Accent color", accented = "Use accent throughout", frosted = "Glass",
	reduce_motion = "Reduce motion", text_size = "Text size", user_rail = "User message rail",
	scheme = "Appearance", clean_chat = "Clean chat by default", compact_transcript = "Compact transcript",
	word_wrap = "Wrap lines", heavier_text = "Heavier text", code_font_size = "Code font size",
	conversation_width = "Conversation width", close_panel_with_last_tab = "Close panel with last tab",
	sounds = "Sounds", sound_done = "Completion sound", sound_request = "Request sound", sound_attention = "Attention sound",
	theme_dark = "Dark theme", interface_font = "Interface font", code_font = "Code font",
	render_math = "Render math", math_font = "Math font", math_size = "Math size",
	send_with = "Send message with", escape_stops = "Escape stops the current response",
	sidebar_collapsed = "Collapse sidebar", sidebar_width = "Sidebar width", sidebar_compact = "Compact sidebar",
	sidebar_sort = "Sort chats by", sidebar_by_project = "Group by project", sidebar_by_device = "Group by device",
	sidebar_device_first = "Group devices before projects", sidebar_show_branch = "Show branches",
	sidebar_show_pr = "Show pull requests", sidebar_show_harness = "Show agents",
	sidebar_show_project_icon = "Show project icons", sidebar_show_location = "Show locations",
	sidebar_show_archived = "Show archived chats", sidebar_show_project_filter = "Show project filter",
	sidebar_show_empty_projects = "Show empty projects", sidebar_keep_active = "Keep active chats visible",
	files_tree = "Show file tree", diff_split = "Side-by-side diffs", diff_wrap = "Wrap long diff lines",
	markdown_code_fit = "Wrap Markdown code blocks", panel_width = "Work panel width", preview_width = "Preview width",
}
local labels = {
	["zeron-dark"] = "Zeron", ristretto = "Ristretto", default = "Default",
	enter = "Enter", mod_enter = "Command-Enter", created = "Date created", updated = "Last update",
	system = "System", light = "Light", dark = "Dark",
}
local function display(key, value)
	if key == "math_size" then return tostring(value) .. "%" end
	if key == "math_font" then
		for _, font in require("@ds/math").FACES do
			if font.value == value then return font.label end
		end
	end
	if key == "panel_width" or key == "preview_width" or key == "sidebar_width" then
		return if value == 0 then "Automatic" else tostring(value) .. " pt"
	end
	if type(value) == "boolean" then return if value then "On" else "Off" end
	return labels[value] or tostring(value)
end
local function settings() return data().settings or {} end
local queued
local function flush()
	if queued then
		local values = queued
		queued = nil
		send("preferences", { values = values })
	end
end
local function decide(action)
	local reviewed = { revision = settings().revision, id = (data().pending or {}).id }
	-- A manual drag or toggle in the debounce window must win over Apply.
	flush()
	send(action, reviewed)
end
local function updates()
	local changes = ui.computed(function() return settings().changes or {} end)
	return ds.Settings.Section { title = "Settings sync",
		ds.Settings.Group {
			ds.Settings.Row { label = "workspace.json",
				description = function() return settings().error or data().file or "Only local appearance, layout, composer and sound preferences are shared." end,
				control = ds.Button { "Reload", size="sm", tone="ghost", id="agent-reload", on_click=function() send("reload") end } },
			ui.show(function() return #changes:get()>0 end, function()
				return ui.column { w_full = true,
					ui.each(changes,function(change,_,item)
						return ds.Settings.Row { label=names[change.key] or change.key,
							control=ds.Text { function()
								local value=item:get() or change
								return display(value.key, value.before) .. "  →  " .. display(value.key, value.after)
							end } }
					end,{ key=function(change) return change.key end,w_full=true }),
					ds.Settings.Row { label=function() return if settings().external then "Changes from file" else "Proposed by Jcode" end,
						control=ui.row {items="center",gap="$space.2",
							ds.Button {"Discard", id="agent-discard", tone="ghost",size="sm",on_click=function() decide("discard") end},
							ds.Button {"Apply", id="agent-apply",size="sm",on_click=function() decide("apply") end} } },
				}
			end),
			ui.show(function() return settings().can_undo and #changes:get()==0 end,function()
				return ds.Settings.Row { label="Changes applied", control=ds.Button {"Undo", id="agent-undo",size="sm",
					tone="secondary",on_click=function() decide("undo") end} }
			end),
		},
	}
end
function M.page()
	send("reload")
	return ds.Settings.Page { title = "Agent controls",
		ds.Settings.Section { title = "Workspace access",
			ui.presence(function()
				return (state:get().token or "") .. "/" .. (if data().available then data().access else "unavailable")
			end, function()
				if data().available then return access() end
				return ds.Settings.Group { ds.Settings.Row { label="No active local session",
					description="Connect to an editable chat on this Mac with an identified Jcode runtime." } }
			end,{w_full=true}),
			ds.Text { "Sending, recording, saving files and changing permissions always require your action.", wrap=true, tone="secondary", style="caption" },
		},
		updates(),
		ui.show(function() return (state:get().notice or "") ~= "" end, function()
			return ds.Text {function() return state:get().notice end, tone="danger", wrap=true}
		end),
	}
end

function M.mirror()
	local view = require("@app/screens/shell/view")
	local side = require("@app/screens/shell/sidebar").options
	require("@ds/markdown") -- owns the code block wrapping preference
	local groups = require("@ds/session_row")
	local diff = require("@ds/git").prefs
	local formula = require("@ds/math")
	local fields = {
		scheme = require("@app/screens/shell/appearance").scheme,
		theme_dark = require("@app/screens/themes/jcode").dark,
		accent = ds.look.accent, accented = ds.look.accented, text_size = ds.look.text_size,
		interface_font = ds.look.interface_font, code_font = ds.look.code_font,
		frosted = require("@ds/material").frosted, reduce_motion = require("@ds/motion").reduce,
		render_math = formula.render, math_font = formula.face, math_size = formula.size,
		user_rail = require("@app/screens/chat/markers").rail_visible,
		sound_done = prefs.sound("done"), sound_request = prefs.sound("request"), sound_attention = prefs.sound("attention"),
		sidebar_collapsed = view.collapsed, sidebar_width = side.width, sidebar_compact = side.compact,
		sidebar_sort = side.sort, sidebar_keep_active = side.details.keep_active,
		files_tree = require("@app/screens/files").tree_shown,
		diff_split = diff.split, diff_wrap = diff.wrap, markdown_code_fit = ds.look.markdown_code_fit,
		preview_width = require("@app/screens/chat/media_preview").preferred_width,
	}
	for _, key in { "branch", "pr", "harness", "project_icon", "location", "archived", "project_filter", "empty_projects" } do
		fields["sidebar_show_" .. key] = side.details[key]
	end
	for key in pairs(names) do fields[key] = fields[key] or prefs[key] end

	local function read()
		local values = {}
		for key, signal in pairs(fields) do values[key] = signal:get() end
		for _, key in { "interface_font", "code_font" } do
			if values[key] == "" then values[key] = "default" end
		end
		local levels = groups.levels(side.organize:get())
		values.sidebar_by_project = table.find(levels, "project") ~= nil
		values.sidebar_by_device = table.find(levels, "device") ~= nil
		values.sidebar_device_first = side.organize_order:get()[1] == "device"
		values.sidebar_width = math.round(values.sidebar_width)
		values.panel_width = if view.panel_width_chosen:get() then math.round(view.panel_width:get()) else 0
		values.preview_width = math.round(values.preview_width)
		return values
	end
	local function apply(snapshot)
		local old = read()
		for key, signal in pairs(fields) do
			local value = snapshot[key]
			if value ~= nil and old[key] ~= value then
				if (key == "interface_font" or key == "code_font") and value == "default" then value = "" end
				signal:set(value)
			end
		end
		if snapshot.panel_width ~= old.panel_width then
			if snapshot.panel_width > 0 then view.panel_width:set(snapshot.panel_width) end
			view.panel_width_chosen:set(snapshot.panel_width > 0)
		end
		if snapshot.sidebar_by_project ~= old.sidebar_by_project or snapshot.sidebar_by_device ~= old.sidebar_by_device
			or snapshot.sidebar_device_first ~= old.sidebar_device_first then
			local order = if snapshot.sidebar_device_first then { "device", "project" } else { "project", "device" }
			local enabled = {}
			for _, key in order do
				if snapshot["sidebar_by_" .. key] then table.insert(enabled, key) end
			end
			side.organize_order:set(order)
			side.organize:set(enabled)
		end
	end
	local applying
	ui.effect(function()
		local snapshot = settings().apply
		if not snapshot then applying = nil return end
		if applying == settings().revision then return end
		applying = settings().revision
		ui.batch(function() apply(snapshot) end)
	end)
	local revision = 0
	ui.effect(function()
		queued = read()
		revision += 1
		local here = revision
		ui.after(if revision == 1 or applying then 0 else 110, function()
			if here == revision then flush() end
		end)
	end)
end

local menus = require("@app/screens/chat/agent_menu")
local view = require("@app/screens/shell/view")

local function showRequest(show, showRig, token, step)
	local s = state:peek()
	if s.recording or s.j.transcribing or s.j.transcript or (s.j.decisions or {})[1]
		or view.add_project:peek() or view.palette:peek() or (s.rig or {}).prompt then return false end
	if step.kind == "menu" then return menus.show(step.menu) end
	if step.kind == "panel" and step.panel == "Close" then
		if menus.close() then return true end
		local find = require("@app/screens/chat/find")
		if find.shown:peek() then find.close() return true end
		if require("@app/screens/chat/media_preview").close() then return true end
		if require("@app/screens/chat/trace/view").key({key="Escape"}) then return true end
		if panel:peek() == "" and not require("@app/screens/rig").active() then
			if view.files:peek() then view.set_files(false) end
		else show("") end
		return true
	end
	menus.close()
	if step.kind == "rig" then
		showRig(step.section)
	elseif step.kind == "panel" then
		if step.panel == "Model picker" then
			return require("@app/screens/chat/shared").open_model_picker()
		elseif step.panel == "Find" then
			return require("@app/screens/chat/find").open()
		elseif step.panel == "Sidebar" or step.panel == "Hide sidebar" then
			view.collapsed:set(step.panel == "Hide sidebar")
		elseif step.panel == "Expand panel" or step.panel == "Restore panel" then
			if not view.files:peek() then return false end
			if view.expanded:peek() ~= (step.panel == "Expand panel") then view.toggle_expanded() end
		else
			show(step.panel)
		end
	elseif step.kind == "row" or step.kind == "diff" then
		return require("@app/screens/chat/markers").reveal(token, {
			row=step.row, kind=if step.kind == "diff" then "turn_diff" elseif step.result then "result" else "message" },0) == true
	elseif step.kind == "settings" then
		route.settings(step.page)
	elseif step.kind == "card" then
		return require("@app/screens/chat/markers").present_card(token,step.card,step.pin)
	else
		return false
	end
	return true
end

function M.install(show, showRig)
	local display = require("@app/screens/chat/display_mode")
	local shared = require("@app/screens/chat/shared")
	local trace = ui.shared("astra.trace", {})
	local seen, previous
	local pending_card = ui.shared("astra.show.card","")
	ui.effect(function()
		local s = state:get()
		local key = pending_card:get()
		if key == "" then return end
		local id = string.gsub(key,"^pin:","")
		local prefix = tostring(s.token) .. "/surface/"
		if not s.ade or not s.ade.granted or string.sub(id,1,#prefix) ~= prefix
			or s.recording or s.j.transcribing or (s.j.decisions or {})[1] then pending_card:set("") end
	end)
	ui.effect(function()
		local s, a = state:get(), data()
		if not s.j or not s.token or not a.granted then previous=nil return end
		local place = ui.shared("astra.rig.place",""):get()
		local active = if place == "Inbox" then "Mail" elseif place == "Files" then "Shared files" elseif place ~= "" then place else panel:get()
		local clean = display.enabled(s.j,s.bookmark_key)
		local page = route.current:get()
		local t = trace:get()
		local current = place == "" and page.name == "session" and page.session == s.j.session_id and shared.shown:get() == s.bookmark_key
		local visible = if current and not (t.open and not t.inline) then shared.visible:get() else {}
		local names, menu = {}, nil
		if current and a.access == "full" and not view.inline_answer() and not (t.open and not t.inline) then
			names, menu = menus.snapshot()
		end
		local focus = if page.name == "settings" then "settings:" .. (page.page or "")
			elseif menu then "menu:" .. menu
			elseif t.open and not t.inline then "Trace"
			elseif active == "OpenRig" then "rig:" .. (s.rig.section or "")
			elseif active ~= "" then active
			elseif require("@app/screens/chat/find").shown:get() then "Find"
			elseif view.files:get() then "Files" else ""
		local sidebar, expanded = not view.collapsed:get(), view.expanded:get()
		local modal = view.add_project:get() or view.palette:get()
		local signature = table.concat({s.token, focus, tostring(sidebar), tostring(expanded), tostring(modal), tostring(clean),
			table.concat(names, ","), table.concat(visible, "\0")}, "/")
		if signature == previous then return end
		previous = signature
		send("observed",{panel=focus, clean=clean, visible=visible, menus=names, sidebar=sidebar, expanded=expanded, modal=modal},s.token)
	end)
	ui.effect(function()
		local request = data().presentation
		if not request or seen == request.id then return end
		seen = request.id
		local token = state:peek().token
		ui.after(0,function()
			local s = state:peek()
			if s.token~=token or not s.ade or not s.ade.granted or (s.ade.presentation or {}).id~=request.id then return end
			local ok = showRequest(show,showRig,token,request.nav)
			send("ack",{id=request.id, ok=ok},token)
		end)
	end)
end
M.open = open
return M
