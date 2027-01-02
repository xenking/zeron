-- Options are the server's label/value pairs. A choice edits a local signal.
-- Only the enclosing form can decide what to do with its final value.
local ds = require("@ds")
local control = require("@ds/control")

return function(p)
	local value = p.value
	if p.dropdown and not p.multiple then
		return ui.row {
			w_full = true, min_w = 0, items = "center", gap = "$space.1",
			ui.column { min_w = 0, grow = 1, basis = 0,
				ds.Select { value = value, options = p.options, name = p.label, on_change = p.on_change,
					size = "sm", w_full = true, disabled = p.locked } },
			if not p.locked and not p.required then ui.show(function() return value:get() ~= nil end, function()
				return ds.IconButton { icon = "close", size = "sm", tone = "quiet", label = "Clear selection",
					on_click = function()
						value:set(nil)
						if p.on_change then p.on_change(nil) end
					end }
			end) else nil,
		}
	end
	local choices = {}
	for i, option in ipairs(p.options) do
		local function chosen()
			if p.multiple then return table.find(value:get() or {}, option.value) ~= nil end
			return value:get() == option.value
		end
		local function choose()
			if p.locked then return end
			local nextValue
			if p.multiple then
				nextValue = table.clone(value:peek() or {})
				local index = table.find(nextValue, option.value)
				if index then table.remove(nextValue, index) else table.insert(nextValue, option.value) end
			elseif value:peek() ~= option.value or p.required then
				nextValue = option.value
			end
			value:set(nextValue)
			if p.on_change then p.on_change(nextValue) end
		end
		choices[i] = ui.row {
			role = if p.multiple then "checkbox" else "radio", label = option.label, checked = chosen,
			min_w = 0, max_w = "100%", items = "center", gap = "$space.2",
			px = "$space.2", py = "$zeron.space.tight", rounded = "$radius.md",
			focusable = not p.locked, disabled = p.locked, focus = control.ring,
			cursor = if not p.locked then "pointer" else nil,
			bg = function() return if chosen() then "$zeron.tone.accent.wash" else "$zeron.secondary.bg" end,
			hover = if not p.locked then { bg = "$zeron.secondary.hover" } else nil,
			on_click = choose,
			on_key = function(e)
				if e.key == " " or e.key == "Enter" then choose() return true end
				return false
			end,
			ui.div {
				w = 14, h = 14, shrink = 0, items = "center", justify = "center",
				rounded = if p.multiple then "$radius.sm" else "$radius.full", border = 1,
				bg = function() return if chosen() then "$zeron.check.on" else "$zeron.check.bg" end,
				border_color = function() return if chosen() then "$zeron.check.on" else "$zeron.check.edge" end,
				ui.show(chosen, function()
					if p.multiple then return ds.Icon { name = "check", size = 11, color = "$zeron.check.mark" } end
					return ui.div { w = 6, h = 6, rounded = "$radius.full", bg = "$zeron.check.mark" }
				end),
			},
			ui.text { option.label, literal = true, wrap = true, min_w = 0, text_size = "$font.size.sm",
				color = function() return if chosen() then "$zeron.tone.accent.ink" else "$text.primary" end },
		}
	end
	return ui.row {
		role = if p.multiple then "group" else "radiogroup", label = p.label,
		w_full = true, min_w = 0, flex_wrap = true, gap = "$space.1", choices,
	}
end
