local RollText = require("@self/roll_text")
local motion = require("@self/motion")

local BOX = {
	grow = true,
	shrink = true,
	basis = true,
	w = true,
	w_full = true,
	min_w = true,
	max_w = true,
	mt = true,
	mb = true,
	ml = true,
	mr = true,
	self = true,
	opacity = true,
}

return ui.component(function(props: { [any]: any }): Node
	local clip, text = ui.ref(), props.text_ref or ui.ref()
	local fade = props.fade or 24
	local fade_start = props.fade_start or fade
	local box: { [any]: any } = {}
	local style: { [any]: any } = {}
	for k, v in props do
		if BOX[k] then
			box[k] = v
		elseif k ~= "fade" and k ~= "fade_start" and k ~= "roll" and k ~= "children" and k ~= "truncate" and k ~= "scroll_hover" and k ~= "text_ref" then
			style[k] = v
		end
	end
	if not props.roll then
		style.glide = nil
	end
	style.ref = text
	style.shrink = 0
	style.wrap = nil
	if style.literal == nil then
		style.literal = true
	end
	-- Translate only the ink, leaving the tab's bounds and hit target fixed.
	local offset
	if props.scroll_hover then
		-- Equal-width renames still need to restart at the first glyph.
		local content = if type(style[1]) == "function" then ui.computed(style[1]) else nil
		if content then style[1] = function() return content:get() end end
		local amount = ui.use_state(0)
		offset = amount
		local running
		local function reset()
			if running then running:cancel() running = nil end
			amount:set(0)
		end
		ui.effect(function()
			reset()
			if not props.scroll_hover:get() or motion.reduced() then return end
			if content then content:get() end
			local width = clip.width or 0
			local overflow = (text.width or 0) - width
			if width > 0 and overflow > 0.5 then
				running = anime.animate(amount, {
					value = overflow, delay = 340, duration = math.max(450, overflow * 20), ease = "linear",
				})
			end
		end)
		ui.on_cleanup(reset)
		style.x = function() return -amount:get() end
	end
	local inner = if props.roll then RollText(style) else ui.text(style)
	box.ref = clip
	box.min_w = box.min_w or 0
	box.overflow = "hidden"
	box.items = "center"
	box.fade_x = function()
		local over = (text.width or 0) - (clip.width or 0)
		local shifted = if offset then offset:get() else 0
		return { if shifted > 0.5 then fade_start else 0, if over - shifted > 0.5 then fade else 0 }
	end
	box[1] = inner
	return ui.row(box)
end)
