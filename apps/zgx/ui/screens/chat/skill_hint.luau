-- Advice belongs to a session and never increments the alerts counter.
local ds = require("@ds")
local Skills = require("@app/screens/chat/skills")

return function(c, visible, open, allowed)
	local hints = ui.computed(function()
		local s = c.state:get()
		local j = s.j
		if not Skills.session(j) or not j.online or j.read_only or s.managed or not visible() then return {} end
		local context = Skills.context(j)
		local change = (context.pending or {})[1]
		if change then
			local text = (if change.enabled then "Pin " else "Unpin ") .. change.name .. " after this turn"
			return { { owner = s.token, id = change.name, change = true, enabled = change.enabled, skill = text, reason = "" } }
		end
		if c.skill:get() ~= "" then return {} end
		local advice = context.advice
		local item = advice and not advice.muted and advice.suggestion
		if not item or not item.id or not item.skill or item.skill == "" then return {} end
		return { { owner = s.token, id = item.id, skill = item.skill, reason = item.reason or "" } }
	end)
	return ui.each(hints, function(hint)
		local function current()
			local s = c.state:peek()
			if not allowed() or s.token ~= hint.owner or not Skills.session(s.j) then return false end
			local context = Skills.context(s.j)
			local pending = (context.pending or {})[1]
			if hint.change then
				return pending and pending.name == hint.id and pending.enabled == hint.enabled
			end
			local advice = context.advice or {}
			return not pending and not advice.muted and (advice.suggestion or {}).id == hint.id
		end
		local function reply(action)
			if not current() then return end
			if hint.change then
				c.cmd("cancel_pin", { name = hint.id })
			else
				Skills.respond(c, hint.owner, hint.id, action)
			end
		end
		local label = if hint.change then hint.skill else "Suggested skill · " .. hint.skill
		local help = if hint.reason == "" then label else label .. "\n" .. hint.reason
		return ui.row {
			id = "skill-hint", w_full = true, min_w = 0, items = "center",
			pl = "$space.3", pr = "$space.2", pt = "$space.2", gap = "$space.1",
			-- Constrain the tooltip host as well as the button inside it.
			ui.column { shrink = 1, min_w = 0,
				ds.Button {
					id = "skill-hint-details", tone = "ghost", size = "xs",
					w_full = true, min_w = 0, justify = "start", px = "$space.1",
					label = label, tooltip = help, on_click = function() if current() then open() end end,
					ds.Icon { name = if hint.change then "pin" else "magic-stick", size = 14, color = "$accent.text" },
					ui.text { hint.skill, literal = true, text_size = "$font.size.sm",
						min_w = 0, shrink = 1, truncate = true, color = "$text.secondary" },
				},
			},
			if not hint.change then ds.Button {
				"Queue once", id = "skill-hint-queue", tone = "secondary", size = "xs", shape = "pill",
				shrink = 0, tooltip = "Queue " .. hint.skill .. " once", on_click = function() reply("accept") end,
			} else nil,
			ds.IconButton {
				id = "skill-hint-dismiss", label = if hint.change then "Cancel change" else "Dismiss suggestion",
				tooltip = if hint.change then "Cancel change" else "Dismiss suggestion",
				tone = "quiet", size = "sm", icon = "close", shrink = 0, on_click = function() reply("dismiss") end,
			},
		}
	end, { w_full = true, key = function(hint)
		return table.concat({ hint.owner, hint.id, tostring(hint.change), hint.skill, hint.reason }, "\0")
	end })
end
