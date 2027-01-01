-- A time axis lives on the Rust side. Its relative coordinates have a
-- common scale even for filtered rows. Unknown times have no bar at all.
local S = require("@app/screens/chat/trace/style")
local ds = require("@ds")
local HoverCard = require("@ds/hover_card")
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
	return ui.row { w_full = true, items = "center", h = S.axisHeight, shrink = 0,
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
	local scroll = ui.use_state(0)
	local pointer, showing = ui.use_state(nil), ui.use_state(false)
	local request, mounted = 0, true
	ui.on_cleanup(function() mounted = false end)
	local function leave()
		request += 1
		pointer:set(nil)
		showing:set(false)
		cursor:set(nil)
	end
	local function hover(e)
		if not e.local_y or not e.local_x then return end
		if not pointer:peek() then
			request += 1
			local key = request
			ui.after(175, function()
				if mounted and request == key and pointer:peek() then showing:set(true) end
			end)
		end
		pointer:set({ x = e.local_x, y = e.local_y })
	end
	local function width() return box.width or 0 end
	local function names()
		-- Leave enough room for the axis when the inspector opens.
		local available = width() - 58
		return math.clamp(math.min(math.floor(available * 0.4), available - 184), 113, 480)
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
			if c.data().playhead_row == id then return "$zeron.tone.accent.wash" end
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
		return ui.row { w_full = true, items = "center", h = S.rowHeight, shrink = 0, bg = picked, hover = { bg = "$hover" },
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
					bg = clear, cursor = "pointer", items = "center",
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
				id = "trace-bar-" .. id, ref = bar, label = tooltip, h = S.rowHeight, w = function() return math.max(0,width()-names()-58) end, min_w = 0,
				relative = true, px = 0, py = 0, bg = clear, cursor = "pointer",
				on_click = function() select(id) end, on_key = c.key,
				on_pointer_move = function(e)
					if e.local_x then cursor:set(math.clamp(e.local_x / math.max(1, bar.width or 1), 0, 1)) end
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
				ui.show(function() return cursor:get() ~= nil end, function()
					return ui.div { absolute = true, top = 0, bottom = 0, w = 1, pointer_events = "none", bg = "$text.tertiary",
						left = function() return percent(cursor:get() or 0) end }
				end),
				ui.show(function() return (c.data().axis or {}).playhead_x ~= nil end, function()
					return ui.div { id = "trace-playhead-" .. id, absolute = true, top = 0, bottom = 0, w = 2,
						pointer_events = "none", bg = "$accent",
						left = function() return math.max(0, (bar.width or 0) - 2) * ((c.data().axis or {}).playhead_x or 0) end }
				end),
			},
			ui.row { w = 58, justify = "end", pr = "$space.2",
				S.caption(function() return S.time(r().duration_ms) end,
					function() return if r().status == "failed" then "$danger" else "$text.secondary" end) },
		}
	end
	local function page(delta)
		local m = c.data()
		local n = math.max(0, (m.total or 0) + (m.padding or 0) - (m.limit or 1))
		c.send("window", nil, math.clamp((m.offset or 0) + delta, 0, n))
	end
	local function more()
		local m = c.data()
		return (m.offset or 0) > 0 or (m.total or 0) > (m.limit or 1)
	end
	-- Keep a single native scroll node and its pixel offset for the entire
	-- gesture. Only ask Rust for a different slice when a row crosses the top.
	-- A small margin covers fractional rows and motion between publications.
	local height = S.rowHeight
	local function start()
		local m = c.data()
		return (m.offset or 0) - #(m.before or {})
	end
	local rows = ui.computed(function()
		local m = c.data()
		local list = table.clone(m.before or {})
		for _, item in ipairs(m.rows or {}) do table.insert(list, item) end
		for _, item in ipairs(m.after or {}) do table.insert(list, item) end
		return list
	end)
	local function count()
		local m = c.data()
		return (m.total or 0) + (m.padding or 0)
	end
	local function visible()
		local m = c.data()
		return if (m.replay or {}).active then m.limit or 1 else math.min(m.limit or 1, m.total or 0)
	end
	-- ZGX dismisses its transient tooltip on wheel input. A single passive
	-- card follows the viewport instead, including fractional row scrolling.
	local function underPointer()
		local point = pointer:get()
		if not point or not showing:get() then return nil end
		local index = math.floor((point.y + scroll:get()) / height) - start() + 1
		return rows:get()[index]
	end
	local function tip()
		local function size() return math.min(292, math.max(1, width() - 12)) end
		local function item() return underPointer() or {} end
		return HoverCard.Tip { id = "trace-hover", absolute = true, pointer_events = "none", w = size,
			px = "$space.2", py = "$space.1", gap = "$zeron.space.hair",
			left = function()
				return math.clamp(((pointer:get() or {}).x or 0) + 10, 4, math.max(4,width()-size()-4))
			end,
			top = function()
				local y = ((pointer:get() or {}).y or 0) + S.axisHeight
				return math.max(0, if y + 82 < (box.height or 0) then y + 16 else y - 76)
			end,
			ui.text { id = "trace-hover-name", function() return item().title or "" end, literal=true, w_full=true, truncate=true,
				text_size="$font.size.sm", weight="$font.weight.medium", color="$text.primary" },
			S.caption(function() return S.status(item()) .. " · " .. S.time(item().duration_ms,true) end),
			S.caption(function() return S.timing(item()) end),
		}
	end
	local applied, requested, lastY, restoring
	ui.effect(function()
		local m = c.data()
		local first = m.offset or 0
		local y = scroll:get()
		if y ~= lastY then
			cursor:set(nil)
			lastY = y
		end
		if first ~= applied then
			applied = first
			if requested ~= first then
				-- On resize the previous viewport may not yet be scrollable.
				-- Reposition after the new spacers and bounds are laid out.
				requested = nil
				restoring = first
				ui.after(0, function()
					if not mounted or restoring ~= first then return end
					scroll:set(first * height)
					restoring = nil
				end)
				return
			end
			requested = nil
		end
		local index = math.clamp(math.floor(y / height), 0, math.max(0, count() - visible()))
		-- Keep one request in flight. Acknowledging it reevaluates this
		-- effect at the latest native offset without rewinding the gesture.
		if restoring == nil and requested == nil and index ~= first and not (m.replay or {}).playing then
			requested = index
			c.send("window", nil, index)
		end
	end)
	return ui.column {
		ref = box, min_w = 0, grow = 1, basis = 0, gap = 0, overflow = "hidden", relative = true,
		h = function() return S.axisHeight + visible() * height + (if more() then S.pagerHeight else 0) end,
		focusable = true, focus = { outline = 0 }, on_key = c.key,
		header(c, names, ticks, cursor),
		ui.scroll { id = "trace-rows-scroll", w_full = true, min_w = 0, offset = scroll,
			h = function() return visible() * height end, shrink = 0,
			on_pointer_move = hover, on_hover = function(inside) if not inside then leave() end end,
			ui.column { w_full = true, gap = 0, shrink = 0,
				ui.div { shrink = 0, h = function() return start() * height end },
				ui.each(rows, row, { key = function(r) return r.id end, w_full = true, gap = 0 }),
				ui.div { shrink = 0, h = function()
					return math.max(0, count() - start() - #rows:get()) * height
				end },
			},
		},
		ui.show(more, function()
			return ui.row { w_full = true, h = S.pagerHeight, items = "center", px = "$space.2", gap = "$space.1",
				S.action("page-up", "alt-arrow-up", "Previous rows", function() page(-c.data().limit) end),
				S.caption(function()
					local total = c.data().total or 0
					local at = math.max(0, scroll:get() / height)
					local last = math.min(total, math.ceil(at) + visible())
					return (math.floor(at) + 1) .. "–" .. last .. " of " .. total
				end, nil, true),
				S.action("page-down", "alt-arrow-down", "Next rows", function() page(c.data().limit) end),
			}
		end),
		ui.show(function() return underPointer() ~= nil end, tip),
	}
end

return function(c)
	local function picked() return c.data().detail ~= nil end
	local function right() return c.width() >= S.inspectorWidth and picked() end
	return ui.column { w_full = true, min_w = 0, shrink = 0,
		on_wheel = function() return c.page().inline == true end,
		ui.row { w_full = true, min_w = 0, shrink = 0, items = "start",
			lanes(c),
			ui.show(right, function()
				return ui.row { w = function() return math.clamp(c.width() * 0.29, 212, 320) end, shrink = 0,
					ui.div { w = 1, bg = "$border", self = "stretch" },
					ui.scroll { id = "trace-detail-scroll", min_w = 0, grow = 1, basis = 0,
						h = function() return math.clamp(S.axisHeight + S.rowHeight * #(c.data().rows or {}), if c.page().mode == "workflow" then 362 else 268, 480) end,
						detail(c) } }
			end),
		},
		ui.show(function() return picked() and not right() end, function()
			return ui.column { w_full = true, S.rule(), detail(c) }
		end),
	}
end
