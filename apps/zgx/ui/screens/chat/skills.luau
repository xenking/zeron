-- Jcode context for Zeron's native composer, completion list and inspector.
local ds = require("@ds")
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
	local cap = if j.running then "queued_prompt_active_skill" else "skill_message_v1"
	return table.find(j.capabilities or {}, cap) ~= nil
end

function M.available(j)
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

function M.select(c, name, pin)
	local s = c.state:peek()
	if not s.j or not s.j.online or s.managed or s.j.read_only or s.draft.uncertain then return end
	if pin and not table.find(s.j.capabilities or {}, "runtime_commands") or not pin and not M.can_once(s.j) then return end
	if pin and M.session(s.j) then
		c.cmd("pin_skill", { name = name, enabled = not M.pinned(s.j, name) })
		if c.skill:peek() == name then
			c.skill:set("")
			c.pinned:set(false)
		end
	else
		c.skill:set(name)
		c.pinned:set(pin)
	end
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
				local pinned = M.pinned(j, name)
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
local function current(c, owner)
	local s = c.state:peek()
	return s.token == owner and not s.managed and s.j.online and not s.j.read_only
end
local function owner(c) return c.state:get().token end

function M.panel(c)
	local function suggestion() return advice(c).suggestion end
	local function pin_line()
		local pins = ctx(c).pinned or {}
		return if #pins == 0 then "No confirmed session modes" else "Pinned · " .. table.concat(pins, ", ")
	end
	return stack(
		row(c.button("Refresh", function() M.refresh(c) end, "secondary", "skills-refresh")),
		line(pin_line),
		each(function() return ctx(c).pending or {} end, function(item)
			local bound = owner(c)
			return stack(line((if item.enabled then "Will pin " else "Will unpin ") .. item.name .. " after this turn · Awaiting Jcode"),
				c.button("Cancel change", function() if current(c, bound) then c.cmd("cancel_pin", { name = item.name }) end end))
		end, function(item) return owner(c) .. "/" .. item.name .. tostring(item.enabled) end),
		each(function() return advice(c).mode_states or {} end, function(phase)
			return stack(title(phase.mode .. " · " .. phase.label), line("Phase · " .. phase.state .. " · " .. phase.source))
		end, function(p) return p.mode .. p.state .. p.label .. p.source end),
		each(function()
			local item = suggestion()
			return if item and not advice(c).muted then { item } else {}
		end, function(item)
			local bound = owner(c)
			local function reply(action)
				if current(c, bound) and (suggestion() or {}).id == item.id then
					c.cmd("suggestion", { id = item.id, action = action })
				end
			end
			return stack(title("Jcode recommendation · " .. item.skill),
				line(function()
					for _, entry in ipairs(c.j().skills or {}) do
						if type(entry) == "table" and entry.name == item.skill and entry.source then
							return "Skill source · " .. entry.source
						end
					end
					return "Source · Jcode suggestion judge"
				end),
				line(item.reason),
				row(c.button("Queue once", function() reply("accept") end, "secondary", "skill-accept"),
					c.button("Dismiss", function() reply("dismiss") end),
					c.button("Mute", function() reply("mute") end)))
		end, function(item) return owner(c) .. "/" .. item.id end),
		ui.show(function() return advice(c).muted == true end,
			c.button("Resume skill suggestions", function() c.cmd("suggestion", { action = "unmute" }) end)),
		line(function() return ctx(c).notice or "" end),
		ui.show(function() return c.skill:get() ~= "" end, function()
			return row(line(function() return c.skill:get() .. (if c.pinned:get() then " · Pinned to draft" else " · Next prompt only") end),
				c.button("Clear skill", function() c.skill:set("") c.pinned:set(false) end))
		end),
		title("Available skills"),
		each(function() return c.j().skills or {} end, function(entry)
			local name = M.info(entry)
			local bound = owner(c)
			local function choose(pin)
				if not current(c, bound) then return end
				M.select(c, name, pin)
				if string.match(c.text:peek(), "^/[^%s]*$") then c.text:set("") end
			end
			return stack(title(name), line(if type(entry) == "table" then entry.description or "" else ""),
				row(c.button("Use once", function() choose(false) end, "secondary"),
					c.button(function() return if M.pinned(c.j(), name) then "Unpin" else "Pin" end, function() choose(true) end)))
		end, function(entry) return owner(c) .. "/" .. M.info(entry) end)
	)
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
