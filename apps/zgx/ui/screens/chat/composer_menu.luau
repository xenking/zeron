-- Both entry points open the same Zeron popover. A page replaces the root
-- list at its anchor, so the previous list never stays open underneath.
local ds = require("@ds")
local Menu = require("@ds/menu")
local Dropdown = require("@ds/dropdown")
local Resize = require("@ds/resize_edge")
local Skills = require("@app/screens/chat/skills")
local MCP = require("@app/screens/chat/mcp_picker")

return function(c, allowed, pins, catalog, actions)
	local function j() return c.state:get().j or {} end
	local function has(cap) return table.find(j().capabilities or {}, cap) ~= nil end
	local function scope()
		local s = c.state:get()
		if s.managed or not s.token or not s.j or s.j.read_only then return nil end
		return s.token .. "/" .. (if s.j.online then s.j.session_id or "" else "offline")
	end
	local function choices()
		local rows = { { value = "attach", label = "Attach a file…", icon = "paperclip" } }
		if not j().online then return rows end
		local function add(value, label, icon, tag)
			table.insert(rows, {value = value, label = label, icon = icon, tag = tag})
		end
		if actions.files.available() then add("mention", "Mention a file", "file-code", "@") end
		local folders = c.state:get().folders or {}
		if folders.can_add and #(folders.roots or {}) > 0 then add("folder", "Add folder…", "add-folder") end
		if Skills.available(j()) then
			if has("runtime_commands") then add("Modes", "Modes", "tuning", "/mode") end
			if Skills.can_once(j()) then add("Skills", "Skills", "magic-stick", "/skills") end
		end
		if MCP.available(j()) then add("MCP", "MCP", "plug-circle") end
		if j().session_id then
			if has("side_questions_v1") then add("Topics", "Side question", "side-chat", "/btw") end
			if has("background_tasks_v1") or has("runtime_commands") then
				add("Swarm", "Workers & tasks", "users-group-rounded")
			end
		end
		return rows
	end

	local function skills(page, active, close, place, navigation)
		local mode = page == "Modes"
		local value = ui.use_state(nil)
		local function choose(name, alt)
			value:set(nil)
			if not active() then return end
			for _, row in ipairs(catalog(c, "")) do
				if row.name ~= name or (row.group ~= "Skills") ~= mode then continue end
				if row.group == "Pending" then c.cmd("cancel_pin", {name = name}) return end
				local pin = mode ~= alt
				if pin and not has("runtime_commands") or not pin and not Skills.can_once(j()) then return end
				if pin and not j().session_id and c.pinned:peek() and c.skill:peek() == name then
					c.skill:set("")
					c.pinned:set(false)
				else
					Skills.select(c, name, pin)
				end
				if not pin then close() end
				return
			end
		end
		return Dropdown {
			embedded = true, keep_open = true, placement = place,
			resize = {id = "skills-resize", label = "Resize " .. page},
			search_leading = navigation.back, on_escape = navigation.escape,
			tab_target = navigation.previous, search_ref = navigation.search,
			label = page, search = if mode then "Find a mode" else "Find a skill", value = value,
			items = function()
				local list = {}
				for _, row in ipairs(catalog(c, "")) do
					if (row.group ~= "Skills") ~= mode then continue end
					local pending, pinned = row.group == "Pending", row.group == "Active"
					local replace = not j().session_id and c.skill:get() ~= "" and c.skill:get() ~= row.name
					table.insert(list, {value = row.name, label = row.name, icon = row.icon, keywords = row.keywords,
						badge = row.origin, badge_tip = row.tip,
						icon_color = if pinned then "$accent" else nil,
						tag = if pending then "Cancel pending" elseif replace then "Replace" else nil,
						disabled = not pending and (if mode then not has("runtime_commands") else not Skills.can_once(j()))})
				end
				return list
			end,
			trailing_item = function(item)
				return ui.row { items = "center", gap = "$space.1", shrink = 0,
					if item.badge then ds.Badge { item.badge, max_w = 84, tooltip = item.badge_tip } else nil,
					Menu.check(function()
						return if mode then table.find(pins(c), item.value) ~= nil else c.skill:get() == item.value and not c.pinned:get()
					end),
				}
			end,
			on_choose = function(name) choose(name, false) end,
			on_alt_choose = function(name) choose(name, true) end,
		}
	end

	local function popup(owner, place, trigger, primary)
		local open = ui.use_state(false)
		local function active() return owner == scope() and allowed() end
		local function close() open:set(false) end
		local view = { j = j, active = active, cmd = c.cmd, has = has }
		local page = ui.use_state("Add")
		local function choose(value)
			if not owner or owner ~= scope() then return end
			if value == "attach" then close() actions.attach() return end
			if not active() then return end
			if value == "Modes" or value == "Skills" then
				page:set(value)
				Skills.refresh(c)
			elseif value == "MCP" then
				page:set(value)
				MCP.refresh(view)
			else
				close()
				if value == "folder" then actions.folder()
				elseif value == "mention" then actions.files.start()
				elseif value == "Swarm" or value == "Topics" then actions.show(value) end
			end
		end
		if primary then
			local anchor = { open = open, page = page }
			for _, name in ipairs({"Add", "Modes", "Skills", "MCP"}) do
				require("@app/screens/chat/agent_menu").bind(name, anchor, function()
					if not active() then return false end
					if name == "Add" then return true end
					for _, entry in ipairs(choices()) do
						if entry.value == name then return true end
					end
					return false
				end, function(target)
					if target == "Add" then page:set("Add") else choose(target) end
					open:set(true)
				end)
			end
		end
		local function build()
			return ui.presence(function() return page:get() end, function(name)
				if name == "Add" then
					return Dropdown {
						embedded = true, placement = place, value = ui.use_state(nil), label = "Add",
						items = choices, search = false, keep_open = true,
						resize = {id = "add-resize", label = "Resize menu"},
						on_choose = choose,
					}
				end
				local previous, search = ui.ref(), ui.ref()
				local function goBack()
					page:set("Add")
					return true
				end
				local function escape()
					-- Modes opened directly from the pinned icons has no parent on the stack.
					if not primary and name == "Modes" then close() return true end
					return goBack()
				end
				local function navigate(e, target)
					if e.key == "Escape" then return escape() end
					if e.key == "Tab" and target:peek() then target:peek():focus() return true end
					return false
				end
				local back = ds.IconButton {
					id = "composer-menu-back", icon = "arrow-left", label = "Back to Add", ref = previous,
					size = "sm", tone = "bar", on_click = goBack,
					on_key = function(e) return navigate(e, search) end,
				}
				if name == "MCP" then
					local body, filter = ui.ref(), ui.use_state("")
					local edge = Resize.new {
						id = "mcp-resize", label = "Resize MCP", min = 100, initial = function() return 266 end,
						max = function() return Resize.maxHeight(54) end,
						content = function() return body.height or 0 end, lower = function() return place.side == "bottom" end,
					}
					return ui.column { relative = true, w_full = true,
						require("@ds/menu_search")(back, { id = "mcp-filter", ref = search, value = filter,
							on_key = function(e) return navigate(e, previous) end,
							label = "Find a server or tool", placeholder = "Find a server or tool" }),
						Menu.Rule {},
						ui.column { p = "$space.1", w_full = true, MCP.body(view, edge.limit, body, filter) },
						edge.handle,
					}
				end
				return skills(name, active, close, place, { back = back, previous = previous, search = search, escape = escape })
			end)
		end
		return ui.popover(Menu.panel {
			open = open, w = 294, placement = place,
			anchor = trigger(function()
				if not open:peek() then
					if not primary and (#pins(c) > 0 or #(Skills.context(j()).pending or {}) > 0) then
						if not active() then return end
						choose("Modes")
					else
						page:set("Add")
					end
				end
				open:toggle()
			end, open), build = build,
		})
	end

	local function attach(disabled, side)
		return ui.presence(scope, function(owner)
			return popup(owner, {side = side, align = "start", offset = 6}, function(toggle)
				return ds.Button { id = "composer-attach", tone = "secondary", shape = "pill",
					size = "sm", icon = true, label = "Add", disabled = disabled, focus_on_press = false,
					on_click = toggle, ds.Icon { name = "plus", size = 18 } }
			end, true)
		end)
	end
	local function control(view)
		local function pending() return (Skills.context(j()).pending or {})[1] end
		local function label()
			local names = pins(c)
			local change = pending()
			if change then return change.name .. " · " .. (if change.enabled then "Pin" else "Unpin") .. " after this turn" end
			return if #names == 0 then "Add" else table.concat(names, ", ") .. " · Pinned"
		end
		local function icons()
			local all = {}
			local phases = (Skills.context(j()).advice or {}).mode_states or {}
			for _, row in ipairs(j().skills or {}) do
				local name, glyph = Skills.info(row)
				if name and glyph then all[name] = glyph end
			end
			for _, phase in ipairs(phases) do
				local _, glyph = Skills.info({name = phase.mode, icon = phase.icon})
				if phase.icon and glyph then all[phase.mode] = glyph end
			end
			local names, out = pins(c), {}
			local function push(name)
				table.insert(out, { name = name, index = #out + 1 })
			end
			local limit = math.clamp(math.floor((view.width() - 225) / 19), 1, 5)
			for i, name in ipairs(names) do
				if i > limit then push("more-horizontal") break end
				local _, fallback = Skills.info(name)
				push(all[name] or fallback or "pin")
			end
			if pending() then push("clock-circle") end
			if #out == 0 then push("plus") end
			return out
		end
		return ui.presence(function()
			if #pins(c) > 0 or pending() ~= nil or (Skills.available(j()) and view.width() >= 400) then
				return scope()
			end
			return nil
		end, function(owner)
			return popup(owner, view.place, function(toggle, open)
				local function name() return pins(c)[1] or "" end
				local function show_name()
					if #pins(c) ~= 1 or pending() then return false end
					local n = utf8.len(name()) or #name()
					return view.width() >= math.max(470, 360 + n * 11)
				end
				return ds.Button {
					id = "jcode-composer-menu", label = label, on_click = toggle,
					tooltip = ui.show(function() return not open:get() end, ds.Tooltip { label }),
					size = "xs", tone = "ghost", gap = "$space.1", px = "$space.1", min_w = 24,
					color = function() return if #pins(c) > 0 or pending() then "$accent" else "$text.tertiary" end,
					ui.each(ui.computed(icons), function(mark)
						return ui.div { id = "mode-icon-" .. mark.index, ds.Icon { name = mark.name, size = 15 } }
					end, { key = function(mark) return mark.name .. mark.index end, direction = "row", gap = 3, items = "center" }),
					ui.show(show_name, ui.text { name, id = "mode-label", color = "$accent" }),
				}
			end)
		end)
	end
	return control, attach
end
