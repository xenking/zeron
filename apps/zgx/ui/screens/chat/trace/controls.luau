local ds = require("@ds")
local Slider = require("@ds/slider")
local S = require("@app/screens/chat/trace/style")
local function gap() return ui.div { grow = 1, min_w = 0 } end

local function controls(c)
	local function model() return c.data() end
	local function totals() return model().totals or {} end
	local function replay() return model().replay or {} end
	local function send(name) return function() c.send(name) end end
	local function run()
		if replay().playing then c.send("pause") else c.send("play") end
	end
	local function filter(name)
		return function()
			c.send("filter", nil, if model().filter == name then "all" else name)
		end
	end
	local function pill(k, title, key)
		local function text()
			local t = totals()
			local count = if key == "steps" then t.steps else t[key]
			return title .. (if count and (c.width() >= 995 or k == "all") then " " .. count else "")
		end
		return S.chip("filter-" .. k, text, filter(k), function() return model().filter == k end, S.color({kind=k}))
	end
	local position = ui.use_state(1)
	local filterValue = ui.use_state(model().filter or "all")
	local status = ui.use_state(model().status_filter or "all")
	local q = ui.use_state(model().query or "")
	local revision, pending, alive = 0, nil, true
	ui.on_cleanup(function() alive = false end)
	ui.effect(function()
		local r = replay()
		local n = (r.position_ms or 0) / math.max(1, r.limit_ms or 1)
		if position:peek() ~= n then position:set(n) end
		local selected = model().filter or "all"
		local result = model().status_filter or "all"
		if status:peek() ~= result then status:set(result) end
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
		if r.stepwise then return tostring(r.position_ms or 0) .. " / " .. tostring(r.limit_ms or 0) end
		return S.time(r.position_ms) .. " / " .. S.time(r.limit_ms)
	end
	local function selectSpeed()
		local r = replay()
		local speed = if r.speed == 1 then 4 elseif r.speed == 4 then 10 elseif r.speed == 10 then 25 else 1
		c.send("speed", nil, speed)
	end
	local function isWorkflow() return c.page().mode == "workflow" end
	local function fullWidth() return c.width() >= (if isWorkflow() then 580 else 668) end
	local function search()
		return ds.TextField {
			value = q, input_id = "trace-search", placeholder = "Search steps", name = "Search steps",
			icon = "search", size = "sm", clearable = true, w_full = true,
			on_key = function(e)
				if e.key == "Escape" and q:peek() ~= "" then reset() return true end
				if e.key == "Enter" then c.send(if e.shift then "previous" else "next") return true end
				if e.key == "ArrowDown" or e.key == "ArrowUp" or e.key == "Escape" then return c.key(e) end
				return false
			end,
		}
	end
	local function types()
		if isWorkflow() then return {{"step","Step","attempts"},{"agent","Agent","agents"},{"wait","Wait","waits"}} end
		return {{"model","Model","models"},{"tool","Tool","tools"},{"agent","Agent","agents"},
			{"wait","Wait","waits"},{"background","Background","background"},{"event","Notice","notices"}}
	end
	local function filters()
		local items, chips = {{value="all",label="All"}}, {pill("all","All","steps")}
		for _, item in ipairs(types()) do
			local k, label, key = table.unpack(item)
			table.insert(items, {value=k, label=label})
			table.insert(chips, ui.show(function()
				return (totals()[key] or 0)>0 or model().filter==k
			end, function() return pill(k,label,key) end))
		end
		return ui.row { id="trace-filters", w_full=true, min_w=0, h=30, items="center", gap="$space.1",
			ui.show(fullWidth,function() return ui.row {items="center",table.unpack(chips)} end),
			ui.show(function() return not fullWidth() end, function()
				return ds.Select { options=items, value=filterValue, name="Filter events", size="sm",w=function() return if c.width()<385 then 91 else 116 end,
					on_change=function(value) c.send("filter",nil,value) end }
			end),
			ds.Select { value=status, name="Filter status", size="sm", w=function() return if c.width()<385 then 88 else 112 end,
				options={{value="all",label="Status"},{value="failed",label="Failed"},{value="running",label="Running"},
					{value="waiting",label="Waiting"},{value="queued",label="Queued"},{value="succeeded",label="Success"},
					{value="interrupted",label="Stopped"},{value="cancelled",label="Cancelled"},{value="unknown",label="Partial"}},
				on_change=function(value) c.send("status",nil,value) end },
			ui.show(function() return totals().slowest ~= nil or model().ranked end, function()
				local function ranked() return model().ranked end
				return ui.presence(function() return if c.width()<535 then "icon" else "label" end,function(mode)
					if mode=="icon" then return S.action("slowest","clock-circle","Longest first",send("slowest"),ranked) end
					return S.chip("slowest","Slowest",send("slowest"),ranked,nil,"Order by recorded duration")
				end)
			end),
			ui.show(function()return c.width()>860 end,gap),
			ui.column { grow=2, basis=0, min_w=56, max_w=340, search() },
		}
	end
	local function turnMap()
		local groups = ui.computed(function() return model().groups or {} end)
		return ui.show(function() return #groups:get()>1 and not c.filtering() and not model().ranked end,function()
			return ui.scroll_x {wheel_across=true,w_full=true,h=30,shrink=0,
				ui.row { items="center", shrink=0, h=30, gap="$space.1",
					ui.show(function() return (model().group_count or 0)>#groups:get() end,function()
						return ui.row { shrink=0, S.caption(function()return tostring((model().group_count or 0)-#groups:get()).." earlier" end) }
					end),
					ui.each(groups,function(e,_,source)
						local function group() return source:get() or e end
						local function label()
							local t=group()
							local time=if t.duration_ms then S.time(t.duration_ms) else S.status(t)
							return if t.gap then time else (string.match(t.title or "","^%d+%.") or "").." "..time
						end
						return ui.button { id="trace-group-"..e.id,label=label,tooltip=require("@ds/tooltip").of(function() return group().title end),
							h=26, px="$space.2", py=0, items="center", justify="center", cursor="pointer", rounded="$radius.sm",
							bg=function() return if model().selected==e.id then "$zeron.tone.accent.wash" else "$zeron.secondary.bg" end,
							hover={bg="$hover"},on_click=function()
								if group().collapsed then c.send("toggle",e.id) end
								c.send("select",e.id)
							end,
							S.caption(label,function() return if group().gap then "$text.tertiary" else S.color({kind="turn",status=group().status}) end) }
					end,{direction="row",gap="$space.1",key=function(t) return t.id end})
				} }
		end)
	end
	local top = ui.column { w_full=true, gap="$space.1", px="$space.2", py="$space.1",
		ui.show(function() return c.page().inline end,function()
			return ui.row { w_full=true, h=24, items="center", gap="$space.1",
				S.caption(function() return "Turn trace  ·  "..S.count(totals().steps or 0,"step") end,"$text.primary",true),
				S.action("expand","expand-arrows","Expand timeline",send("expand")),
				S.action("inline-close","close","Close timeline",send("close")),
			}
		end),
		require("@app/screens/chat/trace/usage").summary(c),
		turnMap(),filters(),
	}
	c.reset=reset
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
			ui.show(function() return c.width()>435 end,function() return S.caption(clock) end),
		}
	end)
	return top, bottom
end
return controls
