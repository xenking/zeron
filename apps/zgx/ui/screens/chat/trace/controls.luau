local ds = require("@ds")
local Slider = require("@ds/slider")
local S = require("@app/screens/chat/trace/style")
local function gap() return ui.div { grow = 1, min_w = 0 } end

local function controls(c)
	local function model() return c.data() end
	local function axis() return model().axis or {} end
	local function totals() return model().totals or {} end
	local function replay() return model().replay or {} end
	local function send(name) return function() c.send(name) end end
	local function run()
		if replay().playing then c.send("pause") else c.send("play") end
	end
	local function move(k)
		return function()
			local a = axis()
			if (a.zoom or 1) <= 1 then return end
			c.send("pan", nil, math.clamp((a.pan or 0) + k / (a.zoom - 1), 0, 1))
		end
	end
	local function scale(k)
		return function() c.send("zoom", nil, (axis().zoom or 1) * k) end
	end
	local function filter(name)
		return function()
			c.send("filter", nil, if model().filter == name then "all" else name)
		end
	end
	local function pill(k, title)
		return S.chip("filter-" .. k, title, filter(k), function() return model().filter == k end, S.color({kind=k}))
	end
	local position = ui.use_state(1)
	local filterValue = ui.use_state(model().filter or "all")
	local q = ui.use_state(model().query or "")
	local revision, pending, alive = 0, nil, true
	ui.on_cleanup(function() alive = false end)
	ui.effect(function()
		local r = replay()
		local n = (r.position_ms or 0) / math.max(1, r.limit_ms or 1)
		if position:peek() ~= n then position:set(n) end
		local selected = model().filter or "all"
		if filterValue:peek() ~= selected then filterValue:set(selected) end
		local from = model().query or ""
		if from == pending then pending = nil end
		if not pending and from ~= q:peek() then q:set(from) end
	end)
	ui.effect(function()
		local text = q:get()
		revision += 1
		local here = revision
		pending = text
		ui.after(135, function()
			if not alive or revision ~= here or text ~= pending then return end
			if text ~= (model().query or "") then c.send("search", nil, text) else pending = nil end
		end)
	end)
	local function reset()
		revision += 1
		pending = nil
		q:set("")
		c.send("reset")
	end
	local function clock()
		local r = replay()
		if r.stepwise then return "Step " .. tostring(r.position_ms or 0) .. " / " .. tostring(r.limit_ms or 0) end
		return S.time(r.position_ms) .. " / " .. S.time(r.limit_ms)
	end
	local function selectSpeed()
		local r = replay()
		local speed = if r.speed == 1 then 4 elseif r.speed == 4 then 10 elseif r.speed == 10 then 25 else 1
		c.send("speed", nil, speed)
	end
	local function filtered()
		return c.filtering() or (model().query or "") ~= ""
	end
	local function isWorkflow() return c.page().mode == "workflow" end
	local function fullWidth() return c.width() > 535 end
	local function search()
		return ds.TextField {
			value = q, input_id = "trace-search", placeholder = "Search steps", name = "Search steps",
			icon = "search", size = "sm", clearable = true, w = 145,
			on_key = function(e)
				if e.key == "Escape" and q:peek() ~= "" then reset() return true end
				if e.key == "Enter" then c.send(if e.shift then "previous" else "next") return true end
				if e.key == "ArrowDown" or e.key == "ArrowUp" or e.key == "Escape" then return c.key(e) end
				return false
			end,
		}
	end
	local function filters()
		local items = { {value="all",label="All events"} }
		local options = if isWorkflow() then {"step","agent","wait"} else {"tool","model","agent","wait","background"}
		for _, s in ipairs({"error", "running", "queued", "waiting", "succeeded", "interrupted", "cancelled", "unknown"}) do
			table.insert(options,s)
		end
		for _, s in ipairs(options) do
			table.insert(items, {value=s,label=string.upper(string.sub(s,1,1)) .. string.sub(s,2)})
		end
		return ds.Select { options = items, value = filterValue,
			name = "Filter events", size = "sm", w = 154, on_change = function(value) c.send("filter", nil, value) end }
	end
	local top = ui.column { w_full = true, gap = "$space.1", p = "$space.2",
		ui.row { w_full = true, gap = "$space.1", items = "center", flex_wrap = true,
			ui.show(function() return c.page().inline end, function()
				return ui.text { "Turn trace", literal = true, text_size = "$font.size.sm", color = "$text.primary", weight = "$font.weight.semibold" }
			end),
			ui.show(function() return not c.page().inline end, function()
				return S.caption(function()
					local t, bits = totals(), {}
					if t.active_ms and t.active_ms ~= t.duration_ms then table.insert(bits,S.time(t.active_ms) .. (if t.partial then " observed" else " active")) end
					if t.tool_ms and t.tool_ms > 0 then table.insert(bits,S.time(t.tool_ms) .. " in tools") end
					if t.waiting_ms and t.waiting_ms > 0 then table.insert(bits,S.time(t.waiting_ms) .. " waiting") end
					if c.page().mode == "session" and t.tools then table.insert(bits,S.count(t.tools,"tool call")) end
					return table.concat(bits,"  ·  ")
				end)
			end),
			gap(), search(),
			ui.show(function() return c.page().inline end, function()
				return ui.row { items = "center",
					S.action("expand", "expand-arrows", "Expand timeline", send("expand")),
					S.action("inline-close", "close", "Close timeline", send("close")),
				}
			end),
		},
		require("@app/screens/chat/trace/usage").summary(c),
		ui.row { w_full = true, gap = "$zeron.space.hair", items = "center", flex_wrap = true,
			filters(),
			ui.show(fullWidth, function()
				return ui.row { items = "center",
					if isWorkflow() then pill("step","Step") else pill("model","Model"),
					if not isWorkflow() then pill("tool","Tool") else nil,
					pill("agent","Agent"), pill("wait","Wait"),
				}
			end),
			ui.show(function() return totals().slowest ~= nil end, function()
				return S.chip("slowest", "Slowest", send("slowest"), nil, nil, "Show longest recorded step")
			end),
			ui.show(function() return model().blocker ~= nil end, function()
				return S.chip("blocker", "Blocker", send("blocker"), nil, "$zeron.tone.warning.ink")
			end),
			gap(),
			ui.show(function() return (axis().total_ms or 0) > 0 end, function()
				return ui.row { items = "center",
					S.action("left", "arrow-left", "Pan earlier", move(-0.7)),
					S.action("less", "minus", "Zoom out", scale(0.5)),
					S.chip("fit", "Fit", send("fit"), nil, nil, "Fit the entire time range"),
					S.action("more", "plus", "Zoom in", scale(2)),
					S.action("right", "arrow-right", "Pan later", move(0.7)),
					ui.show(function() return (axis().zoom or 1) > 1 end, function()
						return S.chip("now", "Latest", send("now"))
					end),
				}
			end),
		},
		ui.show(filtered, function()
			return ui.row { w_full = true, items = "center", gap = "$space.1", flex_wrap = true,
				S.caption(function()
					local n = model().matches or 0
					local scope = table.concat({model().host or "", model().actor or ""}, " "):match("^%s*(.-)%s*$")
					return (if n == 0 then "No matches" elseif n == 1 then "1 match" else n .. " matches")
						.. (if scope ~= "" then "  ·  " .. scope else "")
				end, nil, true),
				S.action("previous", "arrow-up", "Previous match", send("previous")),
				S.action("next", "arrow-down", "Next match", send("next")),
				S.chip("reset", "Reset", reset),
			}
		end),
	}
	local function playLabel()
		local r = replay()
		if r.stepwise then return "Step" end
		return if r.playing then "Pause" elseif r.active and r.position_ms < r.limit_ms then "Resume" else "Play"
	end
	local bottom = ui.show(function() return (replay().limit_ms or 0) > 0 end, function()
		return ui.row { id = "trace-transport", w_full = true, min_w = 0, items = "center", gap = "$space.1",
			px = "$space.2", py = "$space.1", flex_wrap = true,
			ui.row { items = "center", gap = "$space.1", shrink = 0,
				ds.Button { id = "trace-play", label = playLabel, size = "xs", w = 69, tone = "primary",
					on_click = run, ui.text { playLabel, text_size = "$font.size.sm", weight = "$font.weight.medium" } },
				S.action("restart", "restart", "Restart replay", send("restart")),
				ui.show(function() return replay().stepwise ~= true end, function()
					return ds.Button { id = "trace-speed", label = "Change playback speed", size = "xs", w = 43, tone = "secondary",
						on_click = selectSpeed, ui.text { function() return tostring(replay().speed or 1) .. "×" end,
							text_size = "$font.size.sm", tabular = true } }
				end),
				ui.show(function() return replay().active end, function()
					return S.action("live", "stop", "End replay and return to the current timeline", send("live"))
				end),
				ui.show(function() return replay().skip_ms ~= nil end, function()
					return S.chip("skip", "Skip gap", send("skip"), nil, nil, "Skip to the next recorded event")
				end),
			},
			ui.column { grow = 1, min_w = 78, basis = 0,
				Slider { value = position, label = "Replay position", min = 0, max = 1, w_full = true,
					on_change = function(v)
						c.send("seek", nil, math.floor((replay().limit_ms or 0) * v + 0.5))
					end },
			},
			S.caption(clock),
		}
	end)
	return top, bottom
end
return controls
