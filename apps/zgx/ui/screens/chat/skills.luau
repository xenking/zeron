-- The composer, /mode and searchable picker share one skill catalogue.
local Origin = require("@app/screens/chat/skills_origin")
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

function M.owner(s)
	return s.token and s.token .. "\0" .. (s.j and s.j.session_id or "")
end

local function attached(s, token)
	return token ~= nil and M.owner(s) == token and not s.managed and s.j ~= nil and s.j.online and not s.j.read_only and s.draft ~= nil
end
local function current(c, owner) return attached(c.state:peek(), owner) end

-- A recommendation belongs to its session, even when another tab suggests
-- a skill under the same name. All entry points share this gate.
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

function M.catalog(c, query)
	local j = c.state:get().j
	local context = M.context(j)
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
		if item.available then continue end
		item.mode = mode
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
		item.group = if item.change then "Pending" elseif item.pinned or item.draftPin then "Active"
			elseif item.mode or item.phase then "Modes" else "Skills"
		item.tip = item.source .. (if item.path then "\n" .. item.path else "")
		item.keywords = item.tip .. " " .. item.description .. " " .. item.reason
		item.owner = M.owner(c.state:get())
		table.insert(filtered, item)
	end
	return filtered
end

function M.clear(c, item)
	if item.draftPin then toggleDraftPin(c, item.name)
	elseif c.skill:peek() == item.name then c.skill:set("") end
end

return M
