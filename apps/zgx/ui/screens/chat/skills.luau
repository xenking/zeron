-- Jcode context for Zeron's native composer, completion list and inspector.
local ds = require("@ds")
local Origin = require("@app/screens/chat/skills_origin")
local SkillActions = require("@app/screens/chat/skill_actions")
local M = {}

local glyphs = {
	plan = "checklist", review = "eye", debug = "action-debug", ask = "chat-round-line", quiet = "moon",
	eye = "eye", checklist = "checklist", concise = "list", ["action-debug"] = "action-debug",
	["file-code"] = "file-code", ["file-diff"] = "file-diff", ["magic-stick"] = "magic-stick",
	["git-commit"] = "git-commit", ["shield-check"] = "shield-check", code = "file-code",
	swarm = "users-group-rounded", multitask = "split-columns", selfdev = "file-code",
	moon = "moon", sun = "sun", crown = "star-bold", star = "star", pin = "pin",
	bug = "action-debug", help = "chat-round-line", todo = "checklist", pencil = "pen",
	verify = "checklist", test = "checklist", write = "pen", docs = "pen",
	search = "search", deploy = "cloud", ["poteto-mode"] = "star-bold",
}

function M.info(row)
	if type(row) == "string" then row = { name = row } end
	if type(row) ~= "table" then return nil end
	local name = row.name or row.id
	if type(name) ~= "string" then return nil end
	local icon = glyphs[row.icon] or glyphs[string.lower(name)]
	if not icon then
		for word in string.gmatch(string.lower(name), "[^%-]+") do
			icon = glyphs[word]
			if icon then break end
		end
	end
	-- Match the Jcode catalog fallback only when metadata is absent.
	return name, icon, row.mode == true or (row.mode == nil and string.sub(name, -5) == "-mode")
end

function M.context(j)
	return (j and j.skill_context) or {}
end

function M.session(j)
	return j and j.session_id and table.find(j.capabilities or {}, "runtime_commands") ~= nil
end

function M.can_once(j)
	if not j then return false end
	local cap = if j.running then "queued_prompt_active_skill" else "skill_message_v1"
	return table.find(j.capabilities or {}, cap) ~= nil
end

function M.available(j)
	if not j then return false end
	local context = M.context(j)
	if #(context.pinned or {}) > 0 or #(context.pending or {}) > 0 then return true end
	local caps = j.capabilities or {}
	return (M.session(j) or table.find(caps, "draft_skills") ~= nil or #(j.skills or {}) > 0)
		and (table.find(caps, "runtime_commands") ~= nil or M.can_once(j))
end

function M.pinned(j, name)
	return table.find(M.context(j).pinned or {}, name) ~= nil
end

function M.refresh(c)
	local s = c.state:peek()
	local j = s.j
	if j and j.online and not s.managed and not j.read_only and (M.session(j) or table.find(j.capabilities or {}, "draft_skills")) then
		c.cmd("skill_catalog", { cwd = c.cwd:peek() })
	end
end

local function toggleDraftPin(c, name)
	local list = table.clone(c.pins:peek())
	local at = table.find(list, name)
	if at then table.remove(list, at) else table.insert(list, name) end
	c.pins:set(list)
end

function M.select(c, name, pin)
	local s = c.state:peek()
	if not s.j or not s.j.online or s.managed or s.j.read_only or not s.draft or s.draft.uncertain then return end
	if pin and not table.find(s.j.capabilities or {}, "runtime_commands") or not pin and not M.can_once(s.j) then return end
	if not pin then
		c.skill:set(name)
		return
	end
	if M.session(s.j) then
		c.cmd("pin_skill", { name = name, enabled = not M.pinned(s.j, name) })
	else
		toggleDraftPin(c, name)
	end
	if c.skill:peek() == name then c.skill:set("") end
end

function M.mentions(c, slash)
	local requested
	ui.effect(function()
		local s = c.state:get()
		local query = c.text:get()
		if c.local_command and c.local_command(query) then return end
		local key = if string.match(query, "^%s*[/$][%w%._:%-]*$") or string.match(query, "^%s*/mode%s") then s.token .. "/" .. c.cwd:get() else nil
		if key and key ~= requested then M.refresh(c) end
		requested = key
	end)
	return ui.computed(function()
		local s = c.state:get()
		local j = s.j or {}
		local commands, skills = {}, {}
		for key, target in pairs(slash) do
			local name = string.sub(key, 2)
			table.insert(commands, { value = name, label = key, detail = target, icon = "command",
				consume = true, target = target, owner = s.token })
		end
		table.sort(commands, function(a, b) return a.value < b.value end)
		for _, row in ipairs(j.skills or {}) do
			local name, glyph, mode = M.info(row)
			if name and name ~= "" then
				local pinned = M.pinned(j, name) or table.find(c.pins:get(), name) ~= nil
				local detail = if pinned then "Pinned · Unpin" elseif mode then "Pin mode" else "Next prompt only"
				local pin = mode or pinned
				if (pin and table.find(j.capabilities or {}, "runtime_commands")) or (not pin and M.can_once(j)) then
					table.insert(commands, { value = name, label = "/" .. name, detail = detail,
						icon = glyph or (if mode then "pin" else "magic-stick"), consume = true,
						pin = pin, owner = s.token })
				end
				if M.can_once(j) then
					table.insert(skills, { value = name, label = name, detail = "Next prompt only",
						icon = glyph or "magic-stick", consume = true, pin = false, owner = s.token })
				end
			end
		end
		return { ["/"] = commands, ["$"] = skills }
	end)
end

local function line(value)
	return ds.Text { value, style = "caption", tone = "secondary", wrap = true, w_full = true, selectable = true }
end
local function title(value)
	return ds.Text { value, style = "body", weight = "$font.weight.semibold", wrap = true, w_full = true }
end
local function stack(...)
	return ui.column { w_full = true, gap = "$space.2", ... }
end
local function row(...)
	return ui.row { w_full = true, gap = "$space.1", items = "center", flex_wrap = true, ... }
end
local function each(get, build, key)
	return ui.each(ui.computed(get), build, { key = key, gap = 8, w_full = true })
end
local function ctx(c) return M.context(c.j()) end
local function advice(c) return ctx(c).advice or {} end
function M.owner(s)
	return s.token and s.token .. "\0" .. (s.j and s.j.session_id or "")
end

local function attached(s, token)
	return token ~= nil and M.owner(s) == token and not s.managed and s.j ~= nil and s.j.online and not s.j.read_only and s.draft ~= nil
end
local function current(c, owner) return attached(c.state:peek(), owner) end
local function owner(c) return M.owner(c.state:get()) end

-- A recommendation belongs to its session, even when another tab suggests
-- a skill under the same name. The composer and inspector use this gate.
function M.respond(c, token, id, action)
	if not current(c, token) or c.state:peek().draft.uncertain then return end
	local j = c.state:peek().j
	local a = M.context(j).advice or {}
	if not M.session(j) then return end
	if action == "unmute" then
		if a.muted then c.cmd("suggestion", { action = action }) end
	elseif id and not a.muted and (a.suggestion or {}).id == id
		and (action == "accept" or action == "dismiss" or action == "mute") then
		c.cmd("suggestion", { id = id, action = action })
	end
end

local function catalog(c, query)
	local j, context = c.j(), ctx(c)
	if not j or not c.state:get().draft then return {} end
	local hints = context.advice or {}
	local pick = if not hints.muted and M.session(j) and j.online and not j.read_only and not c.state:get().managed
		then hints.suggestion else nil
	local selected = c.skill:get()
	local rows, byName = {}, {}
	local function add(name)
		if not byName[name] then
			local item = { name = name, description = "", source = "", status = {} }
			byName[name] = item
			table.insert(rows, item)
		end
		return byName[name]
	end
	-- Merge active state before the catalog. A missing (e.g. project-local)
	-- entry still needs to be removable, without offering to add it again.
	if selected == "" and pick and pick.id and pick.skill and pick.skill ~= "" then add(pick.skill).suggestion = pick end
	if selected ~= "" then add(selected).selected = true end
	for _, name in ipairs(c.pins:get()) do
		local item = add(name)
		item.selected, item.draftPin = true, true
	end
	for _, change in ipairs(context.pending or {}) do add(change.name).change = change end
	for _, name in ipairs(context.pinned or {}) do add(name).pinned = true end
	for _, phase in ipairs(hints.mode_states or {}) do
		local item = add(phase.mode)
		item.icon = select(2, M.info({ name = phase.mode, icon = phase.icon }))
		item.phase = "Phase · " .. phase.state .. " · " .. phase.source
		table.insert(item.status, phase.label)
	end
	for _, entry in ipairs(j.skills or {}) do
		local name, icon, mode = M.info(entry)
		if not name or name == "" then continue end
		local item = add(name)
		item.available = true
		item.icon = item.icon or icon or (if mode then "pin" else nil)
		if type(entry) == "table" then
			local info = Origin.info(entry)
			if item.description == "" then item.description = info.description or "" end
			if not item.origin then
				item.origin, item.source, item.path = info.origin, info.label or info.source or "", info.location
			end
		end
	end
	local filtered = {}
	for _, item in ipairs(rows) do
		local reason = if item.suggestion then item.suggestion.reason or "" else ""
		if query ~= "" and not string.find(string.lower(item.name .. " " .. item.description .. " " .. item.source .. " " .. (item.path or "") .. " " .. reason), query, 1, true) then
			continue
		end
		local status = item.status
		if item.selected then
			table.insert(status, 1, if item.draftPin then "Pinned to draft" else "Next prompt only")
		end
		if item.change then
			table.insert(status, 1, if item.change.enabled then "Pin after this turn" else "Unpin after this turn")
		elseif item.pinned then
			table.insert(status, 1, "Pinned")
		end
		item.status = table.concat(status, " · ")
		item.summary = string.gsub(item.description, "%s+", " ")
		item.reason = reason
		item.icon = item.icon or select(2, M.info(item.name)) or "magic-stick"
		table.insert(filtered, item)
	end
	return filtered
end

local function catalogPanel(c, token)
	local search, offset, expanded = ui.use_state(""), ui.use_state(0), ui.use_state("")
	local function query() return string.lower(string.match(search:get(), "^%s*(.-)%s*$")) end
	local items = ui.computed(function() return catalog(c, query()) end)
	ui.effect(function()
		search:get()
		offset:set(0)
	end)
	local function blocked(s)
		return not attached(s, token) or s.draft.uncertain == true
	end
	local function locked() return blocked(c.state:get()) end
	local function skillRow(first, _, state)
		local name = first.name
		local function item() return state:get() end
		local function clear()
			if blocked(c.state:peek()) then return end
			if state:peek().draftPin then
				toggleDraftPin(c, name)
			elseif c.skill:peek() == name then
				c.skill:set("")
			end
		end
		local function choose(pin)
			if blocked(c.state:peek()) then return end
			local value = state:peek()
			if not value.available and not (pin and value.pinned) then return end
			M.select(c, name, pin)
			if string.match(c.text:peek(), "^/[^%s]*$") then c.text:set("") end
		end
		local function open() return expanded:get() == name end
		local function hasDetails()
			return item().description ~= "" or item().source ~= "" or item().path ~= nil or item().phase ~= nil
		end
		local function pinned() return item().pinned or item().draftPin or false end
		local function headline(button)
			local props = { id = "skill-title-" .. name, grow = 1, basis = 0, min_w = 0, items = "center",
				gap = "$space.2", px = "$space.1", py = "$space.1",
				ds.Icon { name = function() return item().icon end, size = 16,
					color = function() return if pinned() or item().selected or item().suggestion then "$accent" else "$text.secondary" end },
				ui.column { grow = 1, basis = 0, min_w = 0,
					ui.row { w_full = true, min_w = 0, items = "center", gap = "$space.1",
						ds.Text { name, weight = "$font.weight.medium", min_w = 0, truncate = true },
						ui.show(function() return item().origin ~= nil end, function()
							return ds.Badge { function() return item().origin or "" end, max_w = 98,
								tooltip = function() return item().source .. (if item().path then "\n" .. item().path else "") end }
						end),
						if button then ds.Icon { name = function() return if open() then "alt-arrow-down" else "alt-arrow-right" end,
							size = 11, color = "$text.tertiary" } else nil,
					},
					ui.show(function() return item().status ~= "" end, function()
						return ds.Text { function() return item().status end, style = "caption", tone = "accent",
							w_full = true, truncate = true }
					end),
					ui.show(function() return not open() and not item().suggestion and item().status == "" and item().summary ~= "" end, function()
						return ds.Text { function() return item().summary end, id = "skill-summary-" .. name,
							style = "caption", tone = "secondary", truncate = true, w_full = true }
					end),
				},
			}
			if not button then return ui.row(props) end
			props.label, props.expanded, props.cursor = "Details for " .. name, open, "pointer"
			props.bg, props.hover, props.rounded = "#00000000", { bg = "$hover" }, "$radius.md"
			props.on_click = function() expanded:set(if open() then "" else name) end
			return ui.button(props)
		end
		return ui.column { id = "skill-row-" .. name, w_full = true, min_w = 0, shrink = 0, py = "$space.1",
			rounded = "$radius.md", bg = function() return if item().suggestion then "$zeron.secondary.bg" else "#00000000" end,
			ui.row { w_full = true, min_w = 0, items = "center", gap = "$space.1", pr = "$space.1",
				ui.show(hasDetails, function() return headline(true) end, function() return headline(false) end),
				ui.show(function() return item().selected end, function()
					-- Clearing a draft selection never requires the skill to remain in the catalog.
					local function label() return if item().draftPin then "Unpin from draft" else "Clear skill" end
					return ds.IconButton { id = "skill-clear-" .. name, icon = "close", label = label, tooltip = label,
						size = "md", disabled = locked, on_click = clear }
				end, function()
					return ui.show(function()
						return item().available and M.can_once(c.j()) and not item().suggestion
					end, function()
						return ds.IconButton { id = "skill-use-" .. name, size = "md", icon = "plus",
							label = "Add /" .. name .. " to next prompt", disabled = locked,
							on_click = function() choose(false) end }
					end)
				end),
				ui.show(function() return item().change ~= nil end, function()
					return ds.IconButton { id = "skill-cancel-" .. name, icon = "close", label = "Cancel change", size = "md",
						disabled = locked, on_click = function()
							if not blocked(c.state:peek()) and state:peek().change then c.cmd("cancel_pin", { name = name }) end
						end }
				end, function()
					return ui.show(function()
						return c.j() and not item().draftPin and c.has("runtime_commands") and (item().available or item().pinned == true)
					end, function()
						local function label() return (if pinned() then "Unpin " else "Pin ") .. name end
						return ds.IconButton { id = "skill-pin-" .. name, icon = "pin", label = label, tooltip = label,
							size = "md", lit = pinned, disabled = locked, on_click = function() choose(true) end }
					end)
				end),
			},
			ui.show(function() return open() and hasDetails() end, function()
				return ui.column { id = "skill-details-" .. name, w_full = true, min_w = 0, pl = 28, pr = "$space.2", pb = "$space.1",
					ui.show(function() return item().description ~= "" end, function()
						return line(function() return item().description end)
					end),
					ui.show(function() return item().phase ~= nil end, function()
						return line(function() return item().phase or "" end)
					end),
					ui.show(function() return item().source ~= "" or item().path ~= nil end, function()
						return ds.Text { id = "skill-location-" .. name, function()
							local v = item()
							return (if v.source ~= "" then v.source .. (if v.path then " · " else "") else "") .. (v.path or "")
						end, style = "caption", tone = "tertiary", w_full = true, wrap = true, selectable = true }
					end),
				}
			end),
			ui.presence(function() return (item().suggestion or {}).id end, function(id)
				local function answer(action) M.respond(c, token, id, action) end
				return ui.column { w_full = true, min_w = 0, pl = 28, pr = "$space.2", pb = "$space.1", gap = "$space.1",
					line(function() return item().reason end),
					ui.row { w_full = true, items = "center", justify = "between",
						ds.Text { "Suggested", style = "label", tone = "accent" },
						SkillActions("skill", name, answer, locked),
					},
				}
			end, { w_full = true }),
		}
	end
	return ui.column { w_full = true, grow = 1, basis = 0, min_h = 0, gap = "$space.2",
		ui.row { w_full = true, min_w = 0, items = "center", gap = "$space.2",
			ui.column { grow = 1, basis = 0, min_w = 0,
				ds.TextField { input_id = "skills-search", value = search, icon = "search", size = "sm", w_full = true,
					placeholder = "Search skills", clearable = true, escape_clears = true },
			},
			ds.IconButton { icon = "refresh", id = "skills-refresh", size = "sm", shrink = 0, label = "Refresh skills",
				disabled = function() return locked() or not (M.session(c.j()) or c.has("draft_skills")) end,
				on_click = function() if not blocked(c.state:peek()) then M.refresh(c) end end },
		},
		ui.show(function() return advice(c).muted == true and not locked() and M.session(c.j()) end, function()
			return ds.Button { "Resume skill suggestions", size = "xs", tone = "secondary", self = "start",
				on_click = function() M.respond(c, token, nil, "unmute") end }
		end),
		ui.show(function() return (ctx(c).notice or "") ~= "" end, function()
			return line(function() return ctx(c).notice or "" end)
		end),
		ui.show(function() return #items:get() == 0 end, function()
			return ds.Text { function() return if query() == "" then "No skills available" else "No matching skills" end,
				style = "caption", tone = "secondary", w_full = true, align = "center", py = "$space.3" }
		end),
		ui.list { id = "skills-list", data = items, key = "name", row = skillRow, measured = true,
			height = 50, offset = offset, w_full = true, grow = 1, basis = 0, min_h = 0 },
	}
end

function M.panel(c)
	return ui.presence(function() return owner(c) end, function(token)
		return catalogPanel(c, token)
	end, { w_full = true, grow = 1, basis = 0, min_h = 0 })
end

local function tools(source)
	return each(source, function(tool)
		return stack(title(tool.name), line(tool.description or ""))
	end, function(item) return item.name .. (item.description or "") end)
end

local server_row = ui.component(function(props)
	local c, server = props.context, props.server
	local bound = owner(c)
	local confirm = ui.use_state("")
	local uri = ui.use_state("")
	local function act(action, uri)
		if not current(c, bound) then return end
		c.cmd("mcp", { action = action, server = server.name, uri = uri, revision = server.revision })
	end
	local function request(action)
		return function() confirm:set(action) end
	end
	local function status()
		return if server.enabled then "Enabled" else "Disabled"
	end
	return stack(
		title(server.name .. " · " .. status()), line(server.transport .. " · " .. #server.tools .. " tools"),
		if server.enabled then stack(
			ds.TextField { value = uri, placeholder = "Exact skill URI ending in /SKILL.md", w_full = true },
			ui.show(function() return uri:get() ~= "" end,
				c.button("Verify URI on this server", function() act("lookup", uri:peek()) end, "secondary"))
		) else nil,
		row(c.button(if server.enabled then "Disable startup" else "Enable startup",
			request(if server.enabled then "disable" else "enable")),
			if server.enabled then c.button("Refresh", request("refresh"), "secondary") else nil),
		ui.show(function() return confirm:get() ~= "" end, function()
			return stack(line(function()
				return if confirm:get() == "refresh" then "Connect to this configured server now to read its catalog?"
					else "Change automatic startup for new sessions in this project?"
			end), row(c.button("Cancel", request("")),
				c.button("Confirm", function() act(confirm:peek()) confirm:set("") end, "secondary")))
		end),
		each(function() return server.skills end, function(item)
			return stack(title(item.name), line(item.uri), line(item.description),
				if item.dynamic then line("No verifiable manifest") else c.button("Verify & preview", function()
					act("preview", item.uri)
				end, "secondary"))
		end, function(entry) return entry.uri end),
		tools(function() return server.tools end)
	)
end)

function M.tools(c)
	return stack(
		title("Project MCP"),
		ui.show(function() return ctx(c).local_mcp == true end, function()
			return stack(line(function() return c.j().working_dir or "" end),
				c.button("Read project servers", function() c.cmd("mcp", { action = "list" }) end, "secondary", "mcp-list"),
				line(function() return if ctx(c).loading then "Checking server…" else ctx(c).mcp_notice or "" end),
				each(function()
					local preview = ctx(c).preview
					return if preview then { preview } else {}
				end, function(preview)
					local bound = owner(c)
					return stack(title("Verified snapshot · " .. preview.server), line(preview.uri),
						line("Review this external content before attaching it."),
						ui.scroll { w_full = true, h = 210, line(preview.text) },
						row(c.button("Attach SKILL.md", function()
							if current(c, bound) then c.fire("attach_skill", {
								receipt = preview.receipt, server = preview.server, uri = preview.uri,
							}) end
						end, "secondary", "mcp-attach"),
						c.button("Discard", function()
							if current(c, bound) and (ctx(c).preview or {}).receipt == preview.receipt then
								c.cmd("mcp", { action = "discard" })
							end
						end)))
				end, function(preview) return owner(c) .. "/" .. preview.receipt end),
				each(function() return ctx(c).mcp or {} end, function(server) return server_row { context = c, server = server } end,
					function(server) return owner(c) .. server.revision end))
		end, line("Project settings are managed on the machine running this session.")),
		title("Session tools"),
		tools(function() local d = c.j().details return if type(d) == "table" and d[1] and d[1].name then d else {} end)
	)
end
return M
