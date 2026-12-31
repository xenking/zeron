-- One disclosure per tool, inside the original Zeron transcript. Only the
-- disclosure modes outlive row recycling. Never cache a result or diff here.
local ds = require("@ds")
local Results = require("@app/screens/chat/results")
local Diff = require("@app/screens/chat/turn_diff")
local desktop = ui.shared("astra", {})
local expanded = ui.state("chat.jcode.expanded_tools", {})
local M = {}
function M.reveal(token, id, mode)
	if token ~= desktop:peek().token then return end
	local key = token .. "/" .. id
	expanded:set_key(key, if mode == "turn_diff" then "diff" else "result")
end

function M.block(row, token)
	return { kind = "jcode_tool", id = token .. "/" .. row.id, token = token, row = row }
end

local function button(label, action, tone)
	return ds.Button { label, on_click = action, tone = tone or "ghost", size = "xs" }
end

-- Count only a complete, successful, single-file Harness receipt. Requested
-- edits, unstructured output and the aggregate diff for a turn are not proof.
local function changes(raw, file)
	if not raw or #raw > 256 * 1024 then return nil end
	local _, first = string.find(raw, "\n\nFile diff:\n```diff\n", 1, true)
	if not first then return nil end
	local path, hunks = string.match(string.sub(raw, first + 1), "^%-%-%- [^\n]+\n%+%+%+ ([^\n]+)\n(.-\n)```%s*$")
	if not hunks or (file and Results.filename(path) ~= file) then return nil end
	local old, new, added, removed = 0, 0, 0, 0
	for line in string.gmatch(hunks, "([^\n]*)\n") do
		local kind = string.sub(line, 1, 1)
		if kind == "@" then
			if old ~= 0 or new ~= 0 then return nil end
			local a, b = string.match(line, "^@@ %-%d+(,?%d*) %+%d+(,?%d*) @@")
			if not a or a == "," or b == "," then return nil end
			old = if a == "" then 1 else tonumber(string.sub(a, 2))
			new = if b == "" then 1 else tonumber(string.sub(b, 2))
		elseif kind == "-" then
			removed += 1
			old -= 1
		elseif kind == "+" then
			added += 1
			new -= 1
		elseif kind == " " then
			old -= 1
			new -= 1
		elseif line ~= "\\ No newline at end of file" then
			return nil
		end
		if old < 0 or new < 0 then return nil end
	end
	if old == 0 and new == 0 and added + removed > 0 then return { added = added, removed = removed } end
	return nil
end

local function presentation(row)
	local d = row.detail or {}
	local name = d.name or (d.tool or {}).name
	local tasks = if name == "bg" then (desktop:get().j.background or {}).tasks else nil
	local item = Results.presentation(row, tasks)
	if (item.icon == "pen" or item.icon == "pen-new-square" or item.icon == "file-diff")
		and (d.complete or (d.tool or {}).id) and not item.failed then
		item.stats = changes(row.text, item.file)
	end
	return item
end

function M.ownsImages(block, media)
	return block and block.kind == "jcode_tool" and expanded:get()[block.id] == "result"
		and Results.ownsImages(block.row, media)
end

function M.render(block, pictures, media)
	local first = block:peek()
	local owner, key = first.token, first.id
	local now = ui.computed(function() return block:get().row end)
	local item = ui.computed(function() return presentation(now:get()) end)
	local function active()
		local s = desktop:peek()
		return s.token == owner and s.j.online and block:peek().id == key
	end
	local function open() return expanded:get()[key] ~= nil end
	local function toggle()
		if not active() then return end
		expanded:set_key(key, if expanded:peek()[key] then nil else "result")
	end
	local function turn()
		if active() then expanded:set_key(key, "diff") end
	end
	return ui.column {
		w_full = true, gap = "$space.1",
		Results.header(first.row.id, item, toggle, open,
			ui.show(function() return item:get().stats ~= nil end, function()
				return ui.row { items = "center", gap = "$space.1", shrink = 0,
					ui.text { function() return "+" .. ((item:get().stats or {}).added or 0) end,
						text_size = "$font.size.xs", color = "$zeron.diff.added", tabular = true },
					ui.text { function() return "−" .. ((item:get().stats or {}).removed or 0) end,
						text_size = "$font.size.xs", color = "$zeron.diff.removed", tabular = true },
				}
			end)),
		ui.presence(function()
			return expanded:get()[key]
		end, function(mode)
			if mode == "diff" then
				local result = if active() then ui.call_sync("jcode.turn_diff", { token = owner, id = now:peek().id }) else nil
				result = result or { error = "File changes are unavailable for this attachment." }
				return ui.column {
					w_full = true, gap = "$space.2",
					ui.row {
						items = "center", gap = "$space.2", w_full = true,
						button("Back to result", function() expanded:set_key(key, "result") end),
						ds.Text { result.basis or "Turn diff", style = "caption", tone = "secondary", grow = 1, wrap = true },
					},
					if result.error then ds.Text { result.error, wrap = true, style = "caption" }
					else ui.column { w_full = true, h = 240, Diff { raw = result.diff } },
				}
			end
			return Results.detail({button = button}, now, turn, true, pictures, media)
		end, { w_full = true }),
	}
end

return M
