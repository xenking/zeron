-- Display-only protocol notices. Keep the original history intact and retain
-- only disclosure state across transcript recycling and display-mode changes.
local ds = require("@ds")
local Quote = require("@ds/quote")
local Accounts = require("@app/screens/chat/accounts")
local expanded = ui.state("chat.jcode.expanded_events", {})
local Decisions = require("@app/screens/chat/decision_history")
local M = {}

local function preview(text)
	local line = string.match(text, "^%s*([^\r\n]+)") or ""
	return Accounts.mask(Quote.excerpt(line, 78))
end

local function failure(text)
	-- A worker's request budget can stop a turn even after changing providers.
	-- Advice to switch models would not address that limit.
	local reason = string.lower(text)
	if string.find(reason, "limit: requests", 1, true) then
		return "Worker request limit reached · Review the worker budget"
	elseif string.find(reason, "automatic failover exhausted", 1, true) then
		return "No fallback available · Choose another model and retry"
	elseif string.find(reason, "rate limit", 1, true) or string.find(reason, "too many requests", 1, true) then
		return "Rate limit reached · Retry later or choose another model"
	end
	local label = preview(text)
	return if label == "" then "Request failed" else "Error · " .. label
end

-- One route change can produce a provider row and a model row, then matching
-- restore rows. Preserve all lines in order under the first row's identity.
local function settings(rows, first)
	local lines, fallback, restored, target = {}, false, false, nil
	local i = first
	while rows[i] and string.lower(rows[i].role) == "setting_change" do
		local text = rows[i].text or ""
		table.insert(lines, text)
		if string.find(text, "(automatic failover", 1, true) then
			fallback = true
			target = string.match(text, "^Model: .- → (.-) %(automatic failover") or target
		elseif string.find(text, "(returning to the selected model", 1, true) then
			restored = true
		end
		i += 1
	end
	local summary = "Settings changed"
	if fallback then
		summary = "Automatic failover"
		if target then summary ..= " · " .. preview(target) end
		if restored then summary ..= " · Selected model restored" end
	elseif restored then
		summary = "Selected model restored for the next turn"
	end
	return { icon = "routing", summary = summary, detail = table.concat(lines, "\n"), full_only = true }, i
end

local function notice(role, text)
	if role == "error" then
		return { icon = "danger-triangle", summary = failure(text), detail = text, failed = true }
	elseif role == "mode_notice" or role == "swarm_worker_notice" then
		local mode = role == "mode_notice" or string.match(text, "^Modes? loaded: /") ~= nil
		return { icon = "info-circle", summary = preview(text), detail = text, full_only = mode }
	elseif role == "interruption_notice" then
		local n = string.match(text, "^%[User interrupted: (%d+) remaining tool%(s%) skipped%]$")
		local summary = "Interrupted"
		if n then summary ..= " · " .. n .. (if n == "1" then " tool skipped" else " tools skipped") end
		return { icon = "stop", summary = summary, detail = text }
	end
	return nil
end

function M.project(rows, clean)
	local result, i = {}, 1
	while i <= #rows do
		local row = rows[i]
		local role = string.lower(row.role)
		local event
		if role == "setting_change" then
			if clean then i += 1 continue end
			event, i = settings(rows, i)
		else
			event = Decisions.project(row) or notice(role, row.text or "")
			i += 1
		end
		if event then
			if (clean and event.full_only) or event.summary == "" then continue end
			row = table.clone(row)
			row.event = event
		end
		table.insert(result, row)
	end
	return result
end

function M.block(row, owner)
	return { kind = "jcode_event", id = owner .. "/" .. row.id, row = row }
end

function M.render(block)
	local first = block:peek()
	if first.row.event.decision then return Decisions.render(block) end
	local key, id = first.id, first.row.id
	local function event() return block:get().row.event end
	local function open() return expanded:get()[key] == true end
	local function tone() return if event().failed then "$danger" else "$text.secondary" end
	local function toggle()
		if block:peek().id ~= key then return end
		expanded:set_key(key, if expanded:peek()[key] then nil else true)
	end
	local function icon()
		return ds.Icon { name = function() return event().icon or "info-circle" end, size = 14, color = tone }
	end
	local function summary()
		return ui.text { function() return event().summary end, literal = true, min_w = 0, truncate = true,
			text_size = "$font.size.sm", color = tone }
	end
	-- A masked memory receipt carries only the host's safe label.
	if not string.find(first.row.event.detail or "", "%S") then
		return ui.row {
			id = "history-label-" .. id, h = 26, w_full = true, min_w = 0,
			items = "center", gap = "$space.1", icon(), summary(),
		}
	end
	return ui.column {
		w_full = true, min_w = 0, gap = "$space.1",
		ui.button {
			id = "history-event-" .. id, h = 26, w_full = true, min_w = 0, px = 0,
			items = "center", gap = "$space.1", cursor = "pointer", on_click = toggle,
			bg = "#00000000", hover = { bg = "$zeron.secondary.bg" }, rounded = "$radius.sm",
			label = function() return (if open() then "Hide details · " else "Show details · ") .. event().summary end,
			ds.Icon { name = function() return if open() then "alt-arrow-down" else "alt-arrow-right" end,
				size = 12, color = tone },
			icon(), summary(),
		},
		ui.show(open, function()
			return ui.scroll {
				id = "history-detail-" .. id, w_full = true, min_w = 0, max_h = 210,
				ds.Text { function() return event().detail end, style = "caption", tone = "secondary",
					w_full = true, min_w = 0, shrink = 0, wrap = true, selectable = true, pr = "$space.3" },
			}
		end),
	}
end

return M
