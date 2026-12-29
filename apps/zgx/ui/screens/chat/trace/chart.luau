-- A time axis lives on the Rust side. Its relative coordinates have a
-- common scale even for filtered rows. Unknown times have no bar at all.
local S = require("@app/screens/chat/trace/style")
local ds = require("@ds")
local Tip = require("@ds/tooltip")
local detail = require("@app/screens/chat/trace/detail")
local clear = "#00000000"

local function percent(f)
	return string.format("%.5f%%", math.clamp(f, 0, 1) * 100)
end
local function header(c, nameWidth, count, cursor)
	local function tick(i)
		return S.caption(function()
			local a = c.data().axis or {}
			local first = a.start_ms or 0
			return if (a.total_ms or 0) > 0 then S.time(first + ((a.end_ms or first) - first) * i / count()) else ""
		end, "$text.tertiary")
	end
	return ui.row { w_full = true, items = "center", h = 27, shrink = 0,
		ui.row { w = nameWidth, pl = "$space.3", items = "center",
			S.caption(function()
				if cursor:get() then
					local a = c.data().axis or {}
					return "At  " .. S.time(math.floor((a.start_ms or 0) + ((a.end_ms or 0) - (a.start_ms or 0)) * cursor:get()), true)
				end
				return if (c.data().axis or {}).unsynced then "Local clocks" else "Action"
			end, "$text.tertiary") },
		ui.row { grow = 1, min_w = 0, items = "center", justify = "between",
			tick(0), tick(1), tick(2),
			ui.show(function() return count() > 2 end, function() return tick(3) end),
			ui.show(function() return count() == 4 end, function() return tick(4) end),
		},
		ui.row { w = 58, justify = "end", pr = "$space.2", S.caption("Time", "$text.tertiary") },
	}
end

local function lanes(c)
	local box, cursor = ui.ref(), ui.use_state(nil)
	local function width() return box.width or 0 end
	local function names()
		return math.clamp(math.floor(width() * 0.34), 113, 238)
	end
	local function ticks() return if width() < 450 then 2 elseif width() < 670 then 3 else 4 end
	local function select(id) c.send("select", id) end
	local function row(entry, _, source)
		local id = entry.id
		local bar = ui.ref()
		local function r() return source:get() or entry end
		local function active() return c.data().selected == id end
		local function tint() return S.color(r()) end
		local function picked()
			if active() then
				return if r().status == "failed" then "$zeron.tone.danger.wash" else "$zeron.tone.accent.wash"
			end
			local edge = (c.data().detail or {}).edges or {}
			for _, link in ipairs(edge) do
				if link.id == id then return "$zeron.tone.neutral.wash" end
			end
			return clear
		end
		local function name()
			local s = r()
			if s.kind == "step" and s.actor then return s.actor .. "  " .. s.title end
			return s.title or ""
		end
		local function tooltip()
			return name() .. "\n" .. S.status(r()) .. " · " .. S.time(r().duration_ms, true) .. "\n" .. S.timing(r())
		end
		local function tick(i)
			return ui.div { absolute = true, left = function() return percent(i / ticks()) end,
				top = 0, bottom = 0, w = 1, bg = "$border", opacity = 0.54, pointer_events = "none" }
		end
		local function indent() return math.min(4, r().depth or 0) * 10 + 4 end
		local function title_width() return math.max(1, names() - indent() - 35) end
		local function toggle()
			if (r().children or 0) > 0 then c.send("toggle", id) else select(id) end
		end
		return ui.row { w_full = true, items = "center", h = 31, shrink = 0, bg = picked, hover = { bg = "$hover" },
			ui.row { w = names, min_w = 0, pr = "$space.2", items = "center", gap = "$space.1",
				pl = function() return ui.raw(indent(), "Matches depth in the computed title width") end,
				ui.button {
					id = "trace-tree-" .. id, label = function() return (if r().collapsed then "Expand " else "Inspect ") .. name() end,
					w = 21, h = 26, items = "center", justify = "center", px = 0, py = 0, rounded = "$radius.sm",
					bg = clear, hover = { bg = "$hover" }, cursor = "pointer", on_click = toggle,
					ds.Icon { name = function()
						if (r().children or 0) > 0 then return if r().collapsed then "alt-arrow-right" else "alt-arrow-down" end
						return S.icon(r())
					end, size = 14, color = tint },
				},
				ui.button {
					id = "trace-row-" .. id, h = 30, label = name, w = title_width, min_w = 0, px = 0, py = 0,
					tooltip = Tip.of(tooltip), bg = clear, cursor = "pointer", items = "center",
					on_click = function() select(id) end, on_key = c.key,
					ui.text { name, literal = true, w = title_width, min_w = 0, truncate = true, text_size = "$font.size.xs",
						color = function()
							if r().status == "failed" then return "$danger" end
							if not r().matched and c.filtering() then return "$text.tertiary" end
							return "$text.primary"
						end, weight = "$font.weight.medium" },
				},
			},
			ui.button {
				id = "trace-bar-" .. id, ref = bar, label = tooltip, h = 31, w = function() return math.max(0,width()-names()-58) end, min_w = 0,
				relative = true, px = 0, py = 0, bg = clear, tooltip = Tip.of(tooltip), cursor = "pointer",
				on_click = function() select(id) end, on_key = c.key,
				on_pointer_move = function(e)
					if e.local_x and r().x then cursor:set(math.clamp(e.local_x / math.max(1, bar.width or 1), 0, 1)) end
				end,
				on_hover = function(inside) if not inside then cursor:set(nil) end end,
				tick(0), tick(1), tick(2),
				ui.show(function() return ticks() > 2 end, function() return tick(3) end),
				ui.show(function() return ticks() == 4 end, function() return tick(4) end),
				ui.show(function() return r().x ~= nil end, function()
					return ui.div { absolute = true, top = 11, h = 9, pointer_events = "none",
						left = function() return percent(r().x or 0) end,
						w = function() return if r().marker then 2 else percent(r().w or 0) end,
						rounded = "$radius.sm", bg = tint,
						opacity = function() return if r().kind == "gap" then 0.28 elseif r().status == "queued" then 0.6 else 1 end }
				end),
				ui.show(function() return cursor:get() ~= nil or (c.data().axis or {}).playhead_x ~= nil end, function()
					return ui.div { absolute = true, top = 0, bottom = 0, w = 1, pointer_events = "none", bg = "$text.secondary",
						left = function() return percent(cursor:get() or (c.data().axis or {}).playhead_x or 0) end }
				end),
			},
			ui.row { w = 58, justify = "end", pr = "$space.2",
				S.caption(function() return S.time(r().duration_ms) end,
					function() return if r().status == "failed" then "$danger" else "$text.secondary" end) },
		}
	end
	local function page(delta)
		local m = c.data()
		local n = math.max(0, (m.total or 0) - (m.limit or 1))
		c.send("window", nil, math.clamp((m.offset or 0) + delta, 0, n))
	end
	local function more()
		local m = c.data()
		return (m.offset or 0) > 0 or (m.total or 0) > (m.limit or 1)
	end
	local rows = ui.computed(function() return c.data().rows or {} end)
	return ui.column {
		ref = box, min_w = 0, grow = 1, basis = 0, gap = 0, overflow = "hidden",
		header(c, names, ticks, cursor),
		ui.column { w_full = true, on_wheel = function(e)
			if not more() or not e.dy or e.dy == 0 then return false end
			page(math.sign(e.dy) * math.max(1, math.min(6, math.floor(math.abs(e.dy) / 24))))
			return true
		end,
			ui.each(rows, row, { key = function(r) return r.id end, w_full = true }),
		},
		ui.show(more, function()
			return ui.row { w_full = true, items = "center", px = "$space.2", gap = "$space.1",
				S.action("page-up", "alt-arrow-up", "Previous rows", function() page(-c.data().limit) end),
				S.caption(function()
					local m = c.data()
					local start = m.offset or 0
					return (start + 1) .. "–" .. (start + #rows:get()) .. " of " .. (m.total or 0)
				end, nil, true),
				S.action("page-down", "alt-arrow-down", "Next rows", function() page(c.data().limit) end),
			}
		end),
	}
end

return function(c)
	local function picked() return c.data().detail ~= nil end
	local function right() return c.width() >= 642 and picked() end
	return ui.column { w_full = true, min_w = 0,
		ui.row { w_full = true, min_w = 0, items = "start",
			lanes(c),
			ui.show(right, function()
				return ui.row { w = function() return math.clamp(c.width() * 0.29, 212, 320) end, shrink = 0,
					ui.div { w = 1, bg = "$border", self = "stretch" },
					ui.scroll { id = "trace-detail-scroll", min_w = 0, grow = 1, basis = 0,
						h = function() return math.clamp(27 + 31 * #(c.data().rows or {}), if c.page().mode == "workflow" then 362 else 268, 480) end,
						detail(c) } }
			end),
		},
		ui.show(function() return picked() and not right() end, function()
			return ui.column { w_full = true, S.rule(), detail(c) }
		end),
	}
end
