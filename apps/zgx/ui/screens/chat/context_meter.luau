-- The same scale paints occupancy and the automatic compaction point.
-- Only release, Enter or an explicit accessibility action changes the session.
local ds = require("@ds")
local Usage = require("@ds/context_usage")

local function short(n)
	if n < 1000 then return tostring(n) end
	local million = n >= 1000000
	local value = string.format("%.1f", n / (if million then 1000000 else 1000))
	return string.gsub(value, "%.0$", "") .. (if million then "M" else "k")
end

return function(c, open, usage, bar)
	local track = ui.ref()
	local staged = ui.use_state(nil)
	local editing = ui.use_state(false)
	local text = ui.use_state("")
	local drag
	local function reset()
		drag = nil
		staged:set(nil)
		editing:set(false)
	end
	local function binding()
		local u = usage()
		if not open:get() or not u.editable then return nil end
		return table.concat({ c.j().model or "", u.window, u.cap, u.threshold }, "/")
	end
	local bound
	ui.effect(function()
		local key = binding()
		if key ~= bound then bound = key reset() end
	end)
	local function input()
		local s = text:get()
		local n = if string.match(s, "^%d+$") then tonumber(s) else nil
		return if n and n >= 1 and n <= (usage().cap or 0) then n else nil
	end
	local function value()
		return (editing:get() and input()) or staged:get() or usage().threshold
	end
	local function exact()
		if binding() then
			text:set(tostring(value()))
			editing:set(true)
		end
	end
	local function submit(n)
		if not n or not bound or bound ~= binding() then return end
		local u = usage()
		if n < 1 or n > u.cap or n ~= math.floor(n) then return end
		reset()
		if n ~= u.threshold then c.cmd("threshold", { tokens = n }) end
	end
	local function marker()
		local u = usage()
		local enabled = u.editable
		local cap = u.cap
		local step = math.max(1, math.floor(u.window / 100 + 0.5))
		local function move(e)
			if not drag then return end
			local dx = e.x - drag.x
			local offset = math.floor(dx * u.window / drag.width / step + 0.5)
			staged:set(math.clamp(drag.from + offset * step, 1, cap))
		end
		return ui.div {
			id = "context-threshold", label = "Compaction threshold",
			role = if enabled then "slider" else nil,
			value = if enabled then value else nil,
			min = if enabled then 1 else nil, max = if enabled then cap else nil,
			step = if enabled then step else nil,
			value_text = if enabled then function() return Usage.grouped(value() or 0) .. " tokens" end else nil,
			on_change = if enabled then submit else nil, focusable = enabled,
			cursor = if enabled then "col_resize" else nil, absolute = true, top = 0,
			w = 18, h = 18, items = "center", justify = "center", rounded = "$radius.sm",
			left = function()
				local w = track.width or 0
				return math.clamp((value() or 0) / u.window, 0, 1) * w - 9
			end,
			hover = if enabled then { bg = "$hover" } else nil,
			focus = if enabled then { outline = 1, outline_color = "$accent" } else nil,
			on_press = if enabled then function(e)
				if not binding() or not track.width or track.width < 1 then return end
				drag = { x = e.x, width = track.width, from = value() }
				editing:set(false)
			end else nil,
			on_pointer_move = if enabled then move else nil,
			on_release = if enabled then function(e)
				if not drag then return end
				if e.local_y < -18 or e.local_y > 36 then reset() return end
				move(e)
				drag = nil
				submit(staged:peek())
			end else nil,
			on_blur = function() drag = nil staged:set(nil) end,
			on_key = if enabled then function(e)
				if e.key == "Escape" then reset() return true end
				if e.key == "Enter" then
					if staged:peek() then submit(staged:peek()) else exact() end
					return true
				end
				local delta = step * (if e.shift then 10 else 1)
				local v = value()
				if e.key == "ArrowLeft" or e.key == "ArrowDown" then v -= delta
				elseif e.key == "ArrowRight" or e.key == "ArrowUp" then v += delta
				elseif e.key == "Home" then v = 1
				elseif e.key == "End" then v = cap
				else return false end
				staged:set(math.clamp(v, 1, cap))
				return true
			end else nil,
			ui.div { w = 4, h = 15, rounded = 2, pointer_events = "none",
				bg = function() return if staged:get() then "$accent" else "$text.primary" end,
				outline = 1, outline_color = "#11111155" },
		}
	end
	local function editor()
		return ui.row { items = "center", gap = 2,
			ds.TextField { input_id = "context-tokens", name = "Compaction threshold in tokens", size = "sm",
				value = text, autofocus = true, select_on_focus = true, w = 86, inputmode = "numeric",
				on_key = function(e)
					if e.key == "Escape" then reset() return true end
					if e.key == "Enter" then submit(input()) return true end
					return false
				end },
			ds.Button { id = "context-apply", label = "Apply threshold", tone = "ghost", size = "xs", icon = true,
				disabled = function() return input() == nil end, on_click = function() submit(input()) end,
				ds.Icon { name = "check", size = 14 } },
		}
	end
	local function counts()
		local u = usage()
		if not u.window or not u.tokens then return (Usage.lines(u)) end
		local percent = math.floor(u.tokens / u.window * 100 + 0.5)
		return (if u.estimated then "~" else "") .. short(u.tokens) .. " / " .. short(u.window) .. " · " .. percent .. "%"
	end
	return ui.column { w_full = true,
		ui.column { id = "context-meter", relative = true, ref = track, w_full = true, h = 18, justify = "center",
			bar, ui.presence(function()
				local u = usage()
				if not u.window or not u.threshold then return nil end
				return binding() or ("fixed/" .. u.window)
			end, marker) },
		ui.row { w_full = true, items = "center", h = 28,
			ds.Text { counts, style = "caption", grow = 1, truncate = true, min_w = 0 },
			ui.show(function() return usage().threshold ~= nil end, function()
				local function label() return short(value() or 0) end
				return ui.show(editing, editor, function()
					return ui.show(function() return binding() ~= nil end, function()
						return ds.Button { id = "context-edit", size = "xs", tone = "ghost", px = 3, gap = 5,
							label = "Edit threshold", on_click = exact,
							ds.Text { "Compact at", style = "caption", tone = "secondary" },
							ds.Text { label, style = "caption", weight = "$font.weight.semibold" } }
					end, ds.Text { function() return "Compact at " .. label() end, style = "caption" })
				end)
			end),
		},
	}
end
