-- Advice belongs to a session and never increments the alerts counter.
local ds = require("@ds")
local HoverCard = require("@ds/hover_card")
local Origin = require("@app/screens/chat/skills_origin")
local SkillActions = require("@app/screens/chat/skill_actions")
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
			return { { owner = Skills.owner(s), id = change.name, change = true, enabled = change.enabled, skill = text, reason = "" } }
		end
		if c.skill:get() ~= "" then return {} end
		local advice = context.advice
		local item = advice and not advice.muted and advice.suggestion
		if not item or not item.id or not item.skill or item.skill == "" then return {} end
		local info = Origin.lookup(j, item.skill)
		return { { owner = Skills.owner(s), id = item.id, skill = item.skill, reason = item.reason or "",
			origin = info.origin, scope = info.label, location = info.location, description = info.description } }
	end)
	return ui.each(hints, function(hint)
		local function current()
			local s = c.state:peek()
			if not allowed() or Skills.owner(s) ~= hint.owner or not Skills.session(s.j) or not s.j.online
				or s.j.read_only or s.managed or not s.draft or s.draft.uncertain then return false end
			local context = Skills.context(s.j)
			local pending = (context.pending or {})[1]
			if hint.change then
				return pending and pending.name == hint.id and pending.enabled == hint.enabled
			end
			local advice = context.advice or {}
			local suggestion = advice.suggestion
			return not pending and not advice.muted and suggestion and suggestion.id == hint.id
				and suggestion.skill == hint.skill and c.skill:peek() == ""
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
		local name = if hint.change then hint.skill else "/" .. hint.skill
		local help = HoverCard.Tip {
			max_w = 372, px = "$space.3", py = "$space.2", gap = "$space.2",
			ds.Text { name .. (if hint.scope then " · " .. hint.scope else ""),
				weight = "$font.weight.semibold", style = "caption", wrap = true },
			if hint.location then ds.Text { hint.location, style = "caption", tone = "tertiary", wrap = true } else nil,
			if hint.description then ds.Text { hint.description, style = "caption", wrap = true } else nil,
			if hint.reason ~= "" then ds.Text { "Why suggested — " .. hint.reason,
				style = "caption", tone = "secondary", wrap = true } else nil,
		}
		local function locked()
			local s = c.state:get()
			return Skills.owner(s) ~= hint.owner or not s.draft or s.draft.uncertain == true or not s.j
				or not s.j.online or s.j.read_only == true or s.managed == true
		end
		return ui.column { w_full = true, px = "$space.2", pt = "$space.2",
			ui.row {
				id = "skill-hint", w_full = true, min_w = 0, items = "center",
				gap = "$space.1", pl = "$space.2", pr = "$space.1", h = 34,
				rounded = "$radius.xl", border = 1, border_color = "$zeron.composer.edge",
				bg = "$zeron.secondary.bg",
				-- Reserve the actions before measuring the tooltip host.
				ui.column { grow = 1, basis = 0, min_w = 0,
					ui.button {
						id = "skill-hint-details", label = label, tooltip = help, cursor = "pointer",
						w_full = true, min_w = 0, direction = "row", items = "center", gap = "$space.1", h = 28,
						rounded = "$radius.md", bg = "#00000000", hover = { bg = "$hover" },
						on_click = function() if current() then open() end end,
						ds.Icon { name = if hint.change then "pin" else "fast-tier", size = 15, color = "$accent.text" },
						ui.text { name, literal = true, text_size = "$font.size.sm", weight = "$font.weight.medium",
							min_w = 0, shrink = 1, max_w = if hint.change then nil else 270, truncate = true, color = "$text.primary" },
						if hint.origin then ds.Badge { hint.origin, max_w = 76 } else nil,
						if hint.reason ~= "" then ui.text { hint.reason, id = "skill-hint-reason",
							literal = true, text_size = "$font.size.sm", min_w = 0, basis = 0, grow = 1,
							truncate = true, color = "$text.secondary" } else nil,
					},
				},
				if hint.change then ds.IconButton { id = "skill-hint-dismiss", label = "Cancel change",
					icon = "close", size = "md", disabled = locked, on_click = function() reply("dismiss") end }
				else SkillActions("skill-hint", hint.skill, reply, locked),
			},
		}
	end, { w_full = true, key = function(hint)
		return table.concat({ hint.owner, hint.id, tostring(hint.change), hint.skill, hint.reason,
			hint.scope or "", hint.location or "", hint.description or "" }, "\0")
	end })
end
