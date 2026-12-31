-- Expose only the menus mounted in this window. Never expose a menu item's
-- callback. Choosing a model, account, tool or file stays with the user.
local entries = {}
local revision = ui.shared("astra.ade.menu.revision", 0)
local M = {}

function M.bind(name, menu, available, show)
	local anchor = { menu = menu, available = available, show = show }
	entries[name] = anchor
	revision:add(1)
	ui.on_cleanup(function()
		if entries[name] == anchor then
			entries[name] = nil
			revision:add(1)
		end
	end)
end

function M.snapshot()
	revision:get()
	local names, active = {}, nil
	for name, anchor in pairs(entries) do
		if anchor.available() then
			table.insert(names, name)
			if anchor.menu.open:get() then
				if not anchor.menu.page or anchor.menu.page:get() == name then active = name end
			end
		end
	end
	table.sort(names)
	return names, active
end

function M.close()
	for _, anchor in pairs(entries) do
		if anchor.available() and anchor.menu.open:peek() then
			anchor.menu.open:set(false)
			return true
		end
	end
	return false
end

function M.show(name)
	local anchor = entries[name]
	if not anchor or not anchor.available() then return false end
	if not anchor.menu.open:peek() then M.close() end
	if anchor.show then
		anchor.show(name)
	elseif not anchor.menu.open:peek() then
		anchor.menu.toggle()
	end
	return true
end

return M
