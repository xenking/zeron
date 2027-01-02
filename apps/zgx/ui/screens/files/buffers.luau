-- One in-memory draft per tab, host, chat, folder and path. Transport tokens
-- guard live actions but change on reconnect. Only closing a tab retires edits.
local desktop = ui.shared("astra", {})
local M = {}

function M.key(s)
	local w = s.workspace
	return ui.json.encode({s.id, s.bookmark_key, (s.j and s.j.host_id) or w.host, w.session, w.cwd})
end

local buffers = ui.state("jcode.files.buffers", {})
function M.open(target)
	local key, tab = target.buffer_key, target.tab
	if not key then return nil end
	return {
		get = function() return buffers:get()[key] or {} end,
		peek = function() return buffers:peek()[key] or {} end,
		set_key = function(_, path, value)
			local live = false
			for _, t in ipairs(desktop:peek().tabs or {}) do
				if t.id == tab then live = true break end
			end
			if not live then return end
			local files = table.clone(buffers:peek()[key] or {})
			files[path] = value
			buffers:set_key(key, if next(files) then files else nil)
		end,
	}
end

ui.effect(function()
	local s = desktop:get()
	if s.tabs and next(buffers:peek()) then
		local live = {}
		for _, t in ipairs(s.tabs) do live[t.id] = true end
		for key in pairs(buffers:peek()) do
			if not live[ui.json.decode(key)[1]] then buffers:set_key(key, nil) end
		end
	end
end)

return M
