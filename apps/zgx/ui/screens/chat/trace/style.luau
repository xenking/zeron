-- The same legends, labels and clock format apply to all three projections.
local ds = require("@ds")
local Tip = require("@ds/tooltip")
local S = { inlineWidth = 642, rowHeight = 31, axisHeight = 28, pagerHeight = 24 }
local colors = {
	model = "$zeron.visual.series.violet", agent = "$zeron.tone.success.ink",
	tool = "$zeron.visual.series.sky", step = "$zeron.visual.series.teal",
	wait = "$zeron.tone.warning.ink", background = "$zeron.visual.series.sky",
	gap = "$text.tertiary", turn = "$accent", error = "$zeron.tone.danger.ink",
}
local icons = { model = "magic-stick", agent = "user-rounded", tool = "terminal", gap = "minus",
	step = "routing", turn = "chat-round-line", background = "remote-server", wait = "clock-circle" }
local statuses = { running = "Running", succeeded = "Done", cancelled = "Cancelled",
	interrupted = "Stopped", failed = "Failed", waiting = "Waiting", queued = "Queued", unknown = "Partial" }

function S.status(r)
	if r.kind == "gap" then return "Idle" end
	if r.exit~=nil and (r.status=="failed" or r.status=="succeeded") then return "Exit "..tostring(r.exit) end
	if r.kind=="model" then
		if r.status=="succeeded" then return "Answered" end
		if r.status=="unknown" then return if r.response then "Response" else "Recorded" end
	end
	if r.kind=="event" then return "Notice" end
	return statuses[r.status] or "Partial"
end
function S.elapsed(r)
	if r.duration_ms~=nil then return S.time(r.duration_ms) end
	if r.start_ms or r.end_ms then return "At " .. S.time(r.start_ms or r.end_ms) end
	return if r.status=="running" then "Live" else "No time"
end
function S.color(r)
	if r.status == "failed" then return colors.error end
	if r.status == "waiting" then return colors.wait end
	return colors[r.kind] or "$text.secondary"
end
function S.icon(r)
	if r.status == "failed" then return "danger-triangle" end
	if r.status == "interrupted" or r.status == "cancelled" then return "stop" end
	return icons[r.kind] or "clock-circle"
end
function S.time(ms, precise)
	if not ms then return "No time" end
	if ms == 0 then return "0s" end
	if ms < 1000 then return tostring(math.floor(ms)) .. "ms" end
	if ms < 60000 then
		local digits = if precise then "%.3f" else "%.1f"
		local v = string.gsub(string.format(digits, ms / 1000), "%.?0+$", "")
		return v .. "s"
	end
	local minutes = math.floor(ms / 60000)
	if minutes < 60 then return minutes .. "m " .. S.time(ms % 60000, precise) end
	local hours = math.floor(minutes / 60)
	return hours .. "h " .. (minutes % 60) .. "m" .. (if precise then " " .. S.time(ms % 60000, true) else "")
end
function S.count(n, label)
	return tostring(n) .. " " .. label .. (if n == 1 then "" else "s")
end
function S.timing(r)
	local span = if r.start_ms and r.end_ms then S.time(r.start_ms, true) .. " – " .. S.time(r.end_ms, true)
		elseif r.start_ms then "Started " .. S.time(r.start_ms, true)
		elseif r.end_ms then "Ended " .. S.time(r.end_ms, true) else "Timing unavailable"
	return if r.quality == "observed" then span .. "  ·  Approximate" else span
end
function S.rule()
	return ui.div { w_full = true, h = 1, bg = "$border", shrink = 0 }
end
function S.caption(label, color, fill)
	return ui.text { label, literal = true, color = color or "$text.secondary",
		text_size = "$font.size.xs", tabular = true, min_w = 0, truncate = true, grow = if fill then 1 else 0 }
end
function S.text(label, color)
	return ui.text { label, literal = true, text_size = "$font.size.sm", w_full = true, min_w = 0, wrap = true,
		color = color or "$text.primary", selectable = true }
end
function S.action(id, icon, title, action, selected, disabled)
	return ds.IconButton { id = "trace-" .. id, icon = icon, label = title, tooltip = title,
		w = 24, h = 24, size = "sm", tone = "quiet", on_click = action, lit = selected, disabled = disabled }
end
function S.chip(id, label, action, lit, color, tip)
	local function active() return lit and lit() end
	return ui.button {
		id = "trace-" .. id, label = label, tooltip = if tip then Tip.of(tip) else nil,
		h = 24, px = "$space.2", py = 0, min_w = 0, items = "center", justify = "center",
		rounded = "$radius.sm", cursor = "pointer", hover = { bg = "$hover" },
		bg = function() return if active() then "$zeron.tone.accent.wash" else "#00000000" end,
		on_click = action,
		ui.text { label, literal = true, min_w = 0, truncate = true, text_size = "$font.size.xs",
			color = function() return if active() then "$zeron.tone.accent.ink" elseif type(color)=="function" then color() else color or "$text.secondary" end,
			weight = "$font.weight.medium" },
	}
end
return S
