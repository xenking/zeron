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

local icons = {
	read = "file-code", edit = "pen", write = "pen", apply_patch = "file-diff",
	list = "folder", ls = "folder", list_dir = "folder", glob = "search", grep = "search",
	exec = "terminal", test = "terminal", bash = "terminal", shell = "terminal", run = "terminal",
}

local function filename(path)
	if type(path) ~= "string" or #path > 4096 or string.find(path, "://", 1, true)
		or string.find(path, "[%c?=;|<>$`#]") then return nil end
	local name = string.match(path, "([^/\\]+)[/\\]*$")
	return if name and name ~= "." and name ~= ".." and #name <= 255 then name else nil
end

-- Count only a complete, successful, single-file Harness receipt. Requested
-- edits, unstructured output and the aggregate diff for a turn are not proof.
local function changes(raw, file)
	if not raw or #raw > 256 * 1024 then return nil end
	local _, first = string.find(raw, "\n\nFile diff:\n```diff\n", 1, true)
	if not first then return nil end
	local path, hunks = string.match(string.sub(raw, first + 1), "^%-%-%- [^\n]+\n%+%+%+ ([^\n]+)\n(.-\n)```%s*$")
	if not hunks or (file and filename(path) ~= file) then return nil end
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
	local tool = d.tool or {}
	local name = d.name or tool.name
	local info = d.receipts or tool
	local failed = d.failed or d.error ~= nil or tool.is_error or info.codemode_status == "error"
		or info.codemode_status == "interrupted"
	for _, call in ipairs(info.codemode_calls or {}) do
		if call.status == "error" or call.status == "interrupted" then failed = true break end
	end
	local icon = icons[name] or "command"
	local file, stats
	if icon == "pen" or icon == "file-diff" or icon == "folder" or name == "read" then
		local input = Results.input(row)
		local path = if type(input) == "table" then input.file_path or input.path else nil
		file = filename(path)
		if name == "read" and file and string.match(path, "[/\\]$") then icon = "folder" end
		if (icon == "pen" or icon == "file-diff") and (d.complete or tool.id) and not failed then
			stats = changes(row.text, file)
		end
	end
	return { icon = icon, file = file, stats = stats, failed = failed }
end

local function compaction(id, now, open, toggle)
	local function parts()
		local row = now:get()
		local label, detail = string.match(row.text, "^(.-)\n\n(.*)$")
		if (row.detail or {}).running or not detail or not string.find(detail, "%S") then
			return label or row.text, nil
		end
		return label, detail
	end
	local function expandable()
		local _, detail = parts()
		return detail ~= nil
	end
	local function rule()
		return ui.div { grow = 1, min_w = 4, h = 1, bg = "$border" }
	end
	return ui.column {
		w_full = true, gap = "$space.1",
		ui.row {
			w_full = true, items = "center", gap = "$space.2", rule(),
			ui.button {
				id = "compaction-" .. id, h = 24, px = "$space.1", gap = "$space.1",
				items = "center", min_w = 0, bg = "#00000000",
				label = function() return if open() then "Hide compaction details" else "Show compaction details" end,
				disabled = function() return not expandable() end,
				hover = { bg = "$zeron.secondary.bg" }, on_click = toggle,
				ui.show(expandable, function()
					return ds.Icon { name = function() return if open() then "alt-arrow-down" else "alt-arrow-right" end,
						size = 12, color = "$text.secondary" }
				end),
				ui.text { function() local label = parts() return label end, literal = true, min_w = 0, truncate = true,
					text_size = "$font.size.xs", color = "$text.secondary" },
			},
			rule(),
		},
		ui.show(function() return open() and expandable() end, function()
			return ui.scroll {
				max_h = 210, w_full = true,
				ds.Text { function() local _, detail = parts() return detail or "" end, selectable = true,
					wrap = true, w_full = true, style = "caption", tone = "secondary" },
			}
		end),
	}
end

function M.render(block)
	local first = block:peek()
	local owner, key = first.token, first.id
	local now = ui.computed(function() return block:get().row end)
	local item = ui.computed(function() return presentation(now:get()) end)
	local function active()
		local s = desktop:peek()
		return s.token == owner and s.j.online and block:peek().id == key
	end
	local function open() return expanded:get()[key] ~= nil end
	local function summary()
		local tasks = (desktop:get().j.background or {}).tasks
		return Results.summary(now:get(), tasks, open(), item:get().file)
	end
	local function tone()
		return if item:get().failed then "$danger" else "$text.secondary"
	end
	local function toggle()
		if not active() then return end
		expanded:set_key(key, if expanded:peek()[key] then nil else "result")
	end
	if first.row.role == "compaction" then return compaction(first.row.id, now, open, toggle) end
	local function turn()
		if active() then expanded:set_key(key, "diff") end
	end
	return ui.column {
		w_full = true, gap = "$space.1",
		ui.row {
			w_full = true, items = "center", gap = "$space.1",
			ui.button {
				id = "tool-result-" .. first.row.id, shrink = 0, items = "center",
				cursor = "pointer", gap = "$space.1", h = 26, min_w = 26, px = 0, on_click = toggle,
				bg = "#00000000", hover = { bg = "$zeron.secondary.bg" },
				label = function() return (if open() then "Collapse " else "Show result · ") .. summary() end,
				ds.Icon { name = function() return if open() then "alt-arrow-down" else "alt-arrow-right" end, size = 12, color = tone },
				ds.Icon { name = function() return item:get().icon end, size = 14, color = tone },
			},
			ui.text { summary, literal = true, text_size = "$font.size.sm", color = tone, min_w = 0, truncate = true },
			ui.show(function() return item:get().stats ~= nil end, function()
				return ui.row { items = "center", gap = "$space.1", shrink = 0,
					ui.text { function() return "+" .. ((item:get().stats or {}).added or 0) end,
						text_size = "$font.size.xs", color = "$zeron.diff.added", tabular = true },
					ui.text { function() return "−" .. ((item:get().stats or {}).removed or 0) end,
						text_size = "$font.size.xs", color = "$zeron.diff.removed", tabular = true },
				}
			end),
			ui.show(function() return ((now:get().detail or {}).tokens or {}).result ~= nil end, function()
				return ds.Text { function() return tostring(((now:get().detail or {}).tokens or {}).result or 0) .. " tokens" end,
					style = "caption", tone = "tertiary" }
			end),
		},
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
			return ui.scroll {
				id = "tool-output-" .. first.row.id, max_h = 280, w_full = true,
				Results.detail({button = button}, now, turn, true),
			}
		end, { w_full = true }),
	}
end

return M
