-- Display metadata belongs to the winning definition on this chat's host.
-- The server resolves package declarations and installation markers.
local M = {}
local sources = { project = "Project", bundled = "Bundled", user = "User" }

local function field(value)
	if type(value) ~= "string" or not string.find(value, "%S") then return nil end
	return value
end

function M.info(row)
	if type(row) ~= "table" then return {} end
	local package = field(row.package)
	local source = field(row.source)
	local scope = sources[source] or source
	local path = field(row.path)
	return {
		package = package, source = source, source_label = scope, path = path,
		location = path, description = field(row.description),
		origin = package or scope,
		label = if package and scope and package ~= scope then package .. " · " .. scope else package or scope,
	}
end

-- Advice and pins refer to the exact catalogue name, even for remote tabs.
function M.lookup(j, name)
	if type(name) ~= "string" or name == "" then return {} end
	for _, row in ipairs((j and j.skills) or {}) do
		if type(row) == "table" and (row.name or row.id) == name then return M.info(row) end
	end
	return {}
end

return M
