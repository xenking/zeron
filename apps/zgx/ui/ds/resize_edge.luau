-- A scroll view owns its content and offset. Only its height limit changes.
local M = {}

function M.maxHeight(chrome)
	return ((ui.window.size:get() or {}).height or 720) * 0.6 - chrome
end

function M.new(p)
	local size = p.value or ui.use_state(0)
	local held = ui.use_state(false)
	local hover = ui.use_state(false)
	local origin
	local function maximum()
		return math.max(p.min, p.max())
	end
	local function limit()
		local wanted = size:get()
		return math.clamp(if wanted > 0 then wanted else p.initial(), p.min, maximum())
	end
	local function needed()
		if p.enabled and not p.enabled() then return false end
		return held:get() or (maximum() > p.min and p.content() > limit() + 1)
	end
	local function lower()
		return p.lower and p.lower() or false
	end
	local handle = ui.show(needed, function()
		hover:set(false)
		ui.on_cleanup(function()
			origin = nil
			held:set(false)
		end)
		return ui.div {
			id = p.id, label = p.label, cursor = "row_resize", focus_on_press = false,
			absolute = true, left = 0, right = 0, h = 12,
			top = if lower() then nil else 0, bottom = if lower() then 0 else nil,
			items = "center", justify = "center",
			on_hover = function(inside) hover:set(inside) end,
			on_press = function(e)
				if e.clicks == 2 then size:set(0) return end
				origin = { y = e.y, height = limit(), direction = if lower() then 1 else -1 }
				held:set(true)
			end,
			on_pointer_move = function(e)
				if not origin then return end
				local height = origin.height + origin.direction * (e.y - origin.y)
				local cap = math.max(p.min, math.min(maximum(), p.content()))
				size:set(math.clamp(height, p.min, cap))
			end,
			on_release = function()
				origin = nil
				held:set(false)
			end,
			ui.show(function() return hover:get() or held:get() end, function()
				return ui.div { id = p.id .. "-grip", w = 32, h = 3, rounded = "$radius.full",
					bg = "$text.tertiary", pointer_events = "none", aria_hidden = true }
			end),
		}
	end)
	return { limit = limit, handle = handle, dragging = function() return held:get() end }
end

return M
