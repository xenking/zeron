-- Store payloads separately from editable markers, as required by Harness.
-- Keep the threshold compatible with the desktop client's UTF-16 text field.
local M = {}
local blocks = {}
local function marker(id)
	return "[#paste " .. tostring(id) .. "]"
end
local function large(text)
	local units, lines = 0, 1
	for _, scalar in utf8.codes(text) do
		units += if scalar > 65535 then 2 else 1
		if scalar == 10 then lines += 1 end
		if lines > 10 or units > 1000 then return true end
	end
	return false
end
function M.restore(items)
	blocks = {}
	for _, item in ipairs(items or {}) do blocks[item.anchor] = item end
end
function M.selected(text)
	local result, seen = {}, {}
	for index in string.gmatch(text, "%[#paste (%d+)%]") do
		local anchor = tonumber(index)
		if blocks[anchor] and not seen[anchor] then
			seen[anchor] = true
			table.insert(result, blocks[anchor])
		end
	end
	return result
end
function M.insert(value, text, editor)
	if not editor or not large(text) or #text > 8 * 1024 * 1024 then return false end
	local id = 1
	local original = value:peek()
	while blocks[id] or string.find(original, marker(id), 1, true) do id += 1 end
	if id > 128 then return false end
	blocks[id] = { anchor = id, text = text }
	local ok = editor:replace_selection(marker(id))
	if ok == false then blocks[id] = nil return false end
	return true
end
function M.previews(c, value, current)
	local ds = require("@ds")
	local items = ui.computed(function()
		local text = value:get()
		local visible = {}
		for _, block in ipairs(current() or {}) do
			if string.find(text, marker(block.anchor), 1, true) then table.insert(visible, block) end
		end
		return visible
	end)
	return ui.each(items, function(block, _, now)
		local open = ui.use_state(false)
		return ui.column { w_full = true, gap = 4,
			c.button(function()
				return (if open:get() then "Hide" else "Preview") .. " paste #" .. block.anchor
			end, function() open:set(not open:peek()) end),
			ui.show(open, function()
				return ui.column { w_full = true,
					ds.Text { function() return now:get().text end, wrap = true, selectable = true, w_full = true },
					c.button("Expand into text", function()
						local text = value:peek()
						local a, b = string.find(text, marker(block.anchor), 1, true)
						if a then value:set(string.sub(text, 1, a - 1) .. now:peek().text .. string.sub(text, b + 1)) end
					end),
				}
			end),
		}
	end, { key = function(block) return c.state:get().token .. "/" .. block.anchor end, w_full = true })
end
return M
