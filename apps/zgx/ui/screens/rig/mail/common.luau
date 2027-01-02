local ds = require("@ds")
local roles = require("@app/screens/shell/roles")
local M = {}

function M.nonempty(value, fallback)
	return if value and value ~= "" then value else fallback or ""
end

local states = {
	["picked-up"] = "Picked up", sent = "Sent", answered = "Answered", claimed = "Claimed",
	pending = "Pending", waiting = "Waiting", accepted = "Accepted", declined = "Declined", done = "Done",
}
function M.status(state) return states[state] or M.nonempty(state) end

function M.join(...)
	local parts = {}
	for _, value in ipairs({ ... }) do
		if value ~= "" and not table.find(parts, value) then table.insert(parts, value) end
	end
	return table.concat(parts, " · ")
end

function M.stamp(at)
	-- Studio timestamps are UTC. Keep their timezone visible if the runtime
	-- does not provide the machine's local clock.
	local clock = string.match(at or "", "T(%d%d:%d%d)")
	local utc = string.match(at or "", "Z$") or string.match(at or "", "[+]00:00$")
	local label = if clock and utc then clock .. " UTC" else at or ""
	return ds.Text { label, style = "caption", tone = "secondary", max_w = 109, truncate = true,
		tabular = true, tooltip = if label ~= "" then at else nil }
end

function M.badge(author, network)
	local role = roles.for_session(nil, nil, author)
	if author == "You" then
		return ui.div { w = 14, h = 14, rounded = "$radius.full", bg = "$accent", shrink = 0 }
	end
	return ds.Icon {
		name = if network then "global" elseif role then role.icon else "users-group-rounded",
		size = 15, color = function()
			if network then return "$zeron.status.working" end
			local current = roles.for_session(nil, nil, author)
			return if current then current.color else "$accent"
		end,
	}
end

function M.line()
	return ui.div { w_full = true, h = 1, shrink = 0, bg = "$border" }
end

function M.muted(text)
	return ds.Text { text, style = "caption", tone = "secondary", wrap = true, w_full = true, selectable = true }
end

function M.icon(id, icon, label, click, disabled)
	return ds.IconButton { id = "rig-mail-" .. id, icon = icon, label = label, tooltip = label,
		tone = "quiet", size = "sm", on_click = click, disabled = disabled }
end

function M.button(id, label, click, disabled, tone, icon)
	return ds.Button {
		id = "rig-mail-" .. id, label = label, size = "sm", tone = tone or "ghost",
		disabled = disabled, on_click = click,
		if icon then ds.Icon { name = icon, size = 14 } else nil,
		ui.text { label, literal = true, max_w = 192, truncate = true },
		tooltip = if #label > 25 then label else nil,
	}
end

return M
