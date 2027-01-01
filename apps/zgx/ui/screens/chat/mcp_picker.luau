-- Opening this picker never reads project configuration or contacts an MCP server.
local ds = require("@ds")
local Menu = require("@ds/menu")
local Project = require("@app/screens/chat/mcp_project")
local M = {}

local function localProject(j)
	return (j.skill_context or {}).local_mcp == true and string.sub(j.working_dir or "", 1, 1) == "/"
end

function M.available(j)
	if not j.online or not j.session_id or j.read_only then return false end
	local s = j.session_tools or {}
	return localProject(j) or (s.count or 0) > 0 or #(s.failed or {}) > 0 or #(s.tools or {}) > 0
		or (s.count == nil and s.tools == nil and table.find(j.capabilities or {}, "session_tools") ~= nil)
end

function M.refresh(c)
	local j = c.j()
	if c.active() and M.available(j) and not j.running and c.has("session_tools") then
		c.cmd("mcp", { action = "tools" })
	end
end

-- The agent may expose only the shared MCP search tool. Startup counts
-- describe discovery, not the number of per-server definitions in ListTools.
local function inventory(snapshot, cached, filter, expanded)
	local servers, groups = {}, {}
	local function server(name)
		if not servers[name] then
			servers[name] = { name = name, tools = {} }
			table.insert(groups, servers[name])
		end
		return servers[name]
	end
	local named, builtin = 0, { name = "Session tools", tools = {} }
	for _, tool in ipairs(snapshot.tools or {}) do
		local source, name = string.match(tool.name, "^mcp__(.-)__(.+)$")
		if source and source ~= "" then
			table.insert(server(source).tools, { name = name, description = tool.description })
			named += 1
		else
			table.insert(builtin.tools, tool)
		end
	end
	for _, name in ipairs(snapshot.failed or {}) do server(name).failed = true end
	for _, item in ipairs(cached) do
		local group = server(item.name)
		group.project = item
		if #group.tools == 0 then
			group.cached = if item.enabled then "Cached" else "Disabled"
			group.tools = item.tools or {}
		end
	end
	table.sort(groups, function(a, b) return a.name < b.name end)
	if #builtin.tools > 0 then table.insert(groups, builtin) end
	local rows = {}
	local function matches(name) return string.find(string.lower(name), filter, 1, true) ~= nil end
	for i, group in ipairs(groups) do
		local entries = {}
		local all = matches(group.name)
		for _, tool in ipairs(group.tools) do
			if all or matches(tool.name) or matches(tool.description or "") then table.insert(entries, tool) end
		end
		if not all and #entries == 0 then continue end
		local key = if group == builtin then "builtin" else "server/" .. group.name
		local isOpen = expanded[key]
		if isOpen == nil then isOpen = filter ~= "" end
		group.open, group.key = isOpen, key
		group.id = "mcp-server-" .. i
		table.insert(rows, group)
		if isOpen then
			table.sort(entries, function(a, b) return a.name < b.name end)
			for _, tool in ipairs(entries) do table.insert(rows, tool) end
		end
	end
	return { rows = rows, named = named }
end

function M.body(c, limit, body, filter)
	local expanded = ui.use_state({})
	local function snapshot() return c.j().session_tools or {} end
	local function context() return c.j().skill_context or {} end
	local function query() return string.lower(filter:get()) end
	local model = ui.computed(function()
		local cached = if localProject(c.j()) then context().mcp or {} else {}
		return inventory(snapshot(), cached, query(), expanded:get())
	end)
	local function canCheck()
		local ctx = context()
		return localProject(c.j()) and not ctx.loading and not ctx.preview and query() == ""
	end
	local function status()
		local s = snapshot()
		if query() ~= "" then return if #model:get().rows == 0 then "No matches" else "" end
		if localProject(c.j()) then
			if context().loading then return "Checking local cache…" end
			if context().mcp_notice then return context().mcp_notice end
		end
		if model:get().named == 0 and (s.count or 0) > 0 then
			return tostring(s.count) .. (if s.count == 1 then " tool in this session" else " tools in this session")
		end
		if #model:get().rows > 0 then return "" end
		if s.unavailable then return "Couldn’t refresh tools" end
		if canCheck() then return "" end
		if not s.tools and c.j().running then return "Available after this turn" end
		if not s.tools and c.has("session_tools") then return "Loading tools…" end
		return "No servers found"
	end
	local function row(item)
		if not item.id then
			return ui.column { w_full = true, pl = 34, pr = 8, py = 4,
				ds.Text { item.name, style = "caption", w_full = true, wrap = true },
				if item.description and item.description ~= "" then ds.Text { item.description,
					style = "caption", tone = "secondary", w_full = true, wrap = true } else nil }
		end
		local count = #item.tools
		local selectable = count > 0 or item.project ~= nil
		local head = Menu.Row {
			id = item.id, label = item.name, disabled = not selectable,
			icon = if item.failed then "danger-triangle" else "plug-circle",
			on_click = function() expanded:set_key({ item.key }, not item.open) end,
			trail = {
				ds.Text { if item.failed then "Failed" elseif item.cached then item.cached .. " · " .. count
					else tostring(count), style = "caption",
					color = if item.failed then "$warning" else "$text.secondary" },
				if selectable then ds.Icon { name = if item.open then "alt-arrow-down" else "alt-arrow-right",
					size = 12, color = "$text.secondary" } else nil,
			},
		}
		if not item.open or not item.project then return head end
		return ui.column { w_full = true, head, Project.settings(c, item.project) }
	end
	return ui.scroll { id = "mcp-scroll", w_full = true, max_h = limit,
		ui.column { ref = body, w_full = true, shrink = 0, gap = "$zeron.list.gap",
			Project.preview(c),
			ui.show(function() return status() ~= "" end,
				ds.Text { status, style = "caption", tone = "secondary", px = "$space.2", py = "$space.1",
					w_full = true, wrap = true }),
			ui.each(ui.computed(function() return model:get().rows end), row, { w_full = true,
				key = function(item, i)
					return tostring(i) .. "/" .. item.name .. "/" .. tostring(item.open) .. "/"
						.. tostring(item.failed) .. "/" .. tostring(item.cached) .. "/" .. tostring(#(item.tools or {}))
						.. "/" .. ((item.project or {}).revision or item.description or "")
				end }),
			ui.show(canCheck, Menu.Row { id = "mcp-check-local", label = "Read project servers", icon = "monitor",
				on_click = function()
					if c.active() and canCheck() then c.cmd("mcp", { action = "list" }) end
				end }),
		},
	}
end

return M
