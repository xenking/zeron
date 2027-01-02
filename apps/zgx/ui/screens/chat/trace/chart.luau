-- A time axis lives on the Rust side. Its relative coordinates have a
-- common scale even for filtered rows. Unknown times have no bar at all.
local S = require("@app/screens/chat/trace/style")
local ds = require("@ds")
local HoverCard = require("@ds/hover_card")
local detail = require("@app/screens/chat/trace/detail")
local clear = "#00000000"

local timeWidth = 78

local function percent(f)
	return string.format("%.5f%%", math.clamp(f, 0, 1) * 100)
end
local function header(c, nameWidth, resultWidth)
	local function send(name) return function() c.send(name) end end
	local function axis() return c.data().axis or {} end
	local function zoom(factor) return function() c.send("zoom",nil,(axis().zoom or 1)*factor) end end
	local function pan(direction)
		return function()
			c.send("pan",nil,math.clamp((axis().pan or 0)+direction/math.max(1,(axis().zoom or 1)-1),0,1))
		end
	end
	local function filtered() return c.filtering() end
	return ui.row { w_full=true, h=S.axisHeight, items="center", shrink=0,
		ui.row { w=nameWidth, pl="$space.2", items="center", min_w=0,
			S.caption(function()
				local m=c.data()
				local n=if filtered() then m.matches or 0 else m.total or 0
				local title=if m.ranked then "Slowest" elseif filtered() then "Matches" else "Activity"
				return title.."  ·  "..n
			end,nil,true),
			ui.show(filtered,function()
				return ui.row {
					S.action("previous","arrow-up","Previous match",send("previous")),
					S.action("next","arrow-down","Next match",send("next")),
					S.action("reset","close","Reset filters",c.reset)}
			end),
			ui.show(function() return not filtered() and not c.data().ranked and c.data().turns_collapsed~=nil and c.width()>=540 end,function()
				return S.chip("expand-all",function()
					return if c.data().turns_collapsed then "Expand all" else "Collapse all"
				end,send("expand_all"))
			end),
			ui.show(function() return c.data().blocker~=nil and c.page().mode=="workflow" end,function()
				return S.action("blocker","clock-circle","Show blocking step",send("blocker"))
			end),
		},
		ui.row { grow=1,basis=0,min_w=0, items="center",justify="end",
			ui.show(function() return c.width()>=690 end,function()
				return S.caption(function()
					local a=axis()
					if c.data().ranked then return "Duration" end
					if a.unsynced then return "Local clocks" end
					if c.page().mode=="session" and a.zoom==1 and not (c.data().replay or {}).active then return "Session · steps per turn" end
					return if a.end_ms and a.end_ms>0 then S.time(a.start_ms).." – "..S.time(a.end_ms) else "Order"
				end,nil,true)
			end),
			ui.show(function() return not c.data().ranked and (axis().total_ms or 0)>0 end,function()
				local function panned() return (axis().zoom or 1)>1 and c.width()>590 end
				return ui.row {items="center",
					ui.show(panned,function() return S.action("left","arrow-left","Pan earlier",pan(-0.7)) end),
					S.action("less","minus","Zoom out",zoom(0.5)), S.chip("fit","Fit",send("fit")),
					S.action("more","plus","Zoom in",zoom(2)),
					ui.show(panned,function() return S.action("right","arrow-right","Pan later",pan(0.7)) end),
				}
			end),
		},
		ui.show(function() return resultWidth()>0 end,function()
			return ui.row {w=resultWidth, pl="$space.2",S.caption("Result")}
		end),
		ui.row {w=timeWidth, justify="end", pr="$space.2",S.caption("Time")},
	}
end

local function lanes(c)
	local box = ui.ref()
	local scroll = ui.use_state(0)
	local pointer, showing = ui.use_state(nil), ui.use_state(false)
	local request, mounted = 0, true
	ui.on_cleanup(function() mounted = false end)
	local function leave()
		request += 1
		pointer:set(nil)
		showing:set(false)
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
	local function resultWidth() return if width()>=530 then 93 else 0 end
	local function names()
		return math.clamp(math.floor((width()-timeWidth-resultWidth())*0.47),135,480)
	end
	local expanded = ui.use_state({id="",height=0})
	local function split()
		local m, size = c.data(), expanded:get()
		if m.selected_index and size.id==m.selected then return m.selected_index+1,size.height end
		return math.huge,0
	end
	local function top(index)
		local at,extra=split()
		return index*S.rowHeight+(if index>=at then extra else 0)
	end
	local function logical(y)
		local at,extra=split()
		return (y-math.clamp(y-at*S.rowHeight,0,extra))/S.rowHeight
	end
	local function ticks() return if width() < 450 then 2 elseif width() < 670 then 3 else 4 end
	local function select(id)
		if c.data().selected==id then c.send("dismiss_detail") else c.send("select", id) end
	end
	local function nameOf(s)
		local label=if s.label and s.label~="" then s.label else s.title or ""
		if c.page().mode=="workflow" and s.actor then return label.."  ·  "..s.actor end
		return label
	end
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
		local function name() return nameOf(r()) end
		local function tooltip()
			return name() .. "\n" .. S.status(r()) .. " · " .. S.elapsed(r()) .. "\n" .. S.timing(r())
		end
		local function tick(i)
			return ui.div { absolute = true, left = function() return percent(i / ticks()) end,
				top = 0, bottom = 0, w = 1, bg = "$border", opacity = 0.54, pointer_events = "none" }
		end
		local function indent() return math.min(4, r().depth or 0) * 10 + 6 end
		local function title_width() return math.max(1, names() - indent() - 35) end
		local function toggle()
			if (r().children or 0) > 0 then c.send("toggle", id) else select(id) end
		end
		local line = ui.row { w_full = true, items = "center", h = S.rowHeight, shrink = 0, bg = picked, hover = { bg = "$hover" },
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
				id = "trace-bar-" .. id, ref = bar, label = tooltip, h = S.rowHeight, w = function() return math.max(0,width()-names()-timeWidth-resultWidth()) end, min_w = 0,
				relative = true, px = 0, py = 0, bg = clear, cursor = "pointer",
				on_click = function() select(id) end, on_key = c.key,
				tick(0), tick(1), tick(2),
				ui.show(function() return ticks() > 2 end, function() return tick(3) end),
				ui.show(function() return ticks() == 4 end, function() return tick(4) end),
				ui.show(function() return r().x ~= nil end, function()
					return ui.div { absolute = true, top = 11, h = 9, pointer_events = "none",
						left = function()
							local w=math.max(1,bar.width or 1)
							return math.min(math.max(0,w-4),w*(r().x or 0))
						end,
						w = function()
							local w=math.max(1,bar.width or 1)
							return math.clamp(if r().marker and not c.data().ranked then 4 else w*(r().w or 0),4,math.max(4,w*(1-(r().x or 0))))
						end,
						rounded = "$radius.sm", bg = tint,
						opacity = function() return if r().kind == "gap" then 0.28 elseif r().status == "queued" then 0.6 else 1 end }
				end),
				ui.show(function() return (c.data().axis or {}).playhead_x ~= nil end, function()
					return ui.div { id = "trace-playhead-" .. id, absolute = true, top = 0, bottom = 0, w = 2,
						pointer_events = "none", bg = "$accent",
						left = function() return math.max(0, (bar.width or 0) - 2) * ((c.data().axis or {}).playhead_x or 0) end }
				end),
			},
			ui.show(function() return resultWidth()>0 end,function()
				return ui.row {w=resultWidth,pl="$space.2",min_w=0,items="center",
					S.caption(function() return S.status(r()) end,function()
						return if r().status=="succeeded" then "$text.secondary" else tint()
					end,true)}
			end),
			ui.row { w = timeWidth, justify = "end", pr = "$space.2",
				S.caption(function() return S.elapsed(r()) end,
					function() return if r().status=="failed" then "$danger" else "$text.secondary" end) },
		}
		return ui.column {w_full=true,min_w=0,shrink=0,line,
			ui.show(active,function()
				local ref=ui.ref()
				ui.effect(function()
					local h=ref.height or 0
					if h>0 and active() then
						local old=expanded:peek()
						if old.id~=id or old.height~=h then expanded:set({id=id,height=h}) end
					end
				end)
				return ui.column {w_full=true,min_w=0,shrink=0,ref=ref,detail(c,id)}
			end)}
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
	-- A small result set can grow into spare space before scrolling.
	local function viewportHeight()
		local m=c.data()
		local maximum=(m.limit or 1)*height
		return if (m.replay or {}).active then maximum else math.min(maximum,top(m.total or 0))
	end
	-- The replay spacer after the last step is part of the scroll range.
	local function maxScroll()
		return math.max(0,top(count())-viewportHeight())
	end
	local function page(delta)
		local m = c.data()
		local n = math.max(0, count() - (m.limit or 1))
		local first=m.offset or 0
		local nextPage=math.clamp(first+delta,0,n)
		if nextPage==first then
			-- An open result can extend past the final logical page.
			scroll:set(if delta>0 then maxScroll() else 0)
		else
			c.send("window",nil,nextPage)
		end
	end
	-- ZGX dismisses its transient tooltip on wheel input. A single passive
	-- card follows the viewport instead, including fractional row scrolling.
	local function underPointer()
		local point = pointer:get()
		if not point or not showing:get() then return nil end
		local at, extra=split()
		local y=point.y+scroll:get()
		if y>=at*height and y<at*height+extra then return nil end
		local index = math.floor(logical(y)) - start() + 1
		return rows:get()[index]
	end
	local function tip()
		local card=ui.ref()
		local function size() return math.min(292, math.max(1, width() - 12)) end
		local function item() return underPointer() or {} end
		return HoverCard.Tip { id = "trace-hover", ref=card, absolute = true, pointer_events = "none", w = size,
			px = "$space.2", py = "$space.1", gap = "$zeron.space.hair",
			left = function()
				return math.clamp(((pointer:get() or {}).x or 0) + 10, 4, math.max(4,width()-size()-4))
			end,
			top = function()
				local y = ((pointer:get() or {}).y or 0) + S.axisHeight
				local h=card.height or 0
				local bottom=math.max(0,(box.height or 0)-h-4)
				return math.clamp(if y+16<=bottom then y+16 else y-h-8,0,bottom)
			end,
			ui.text { id = "trace-hover-name", function() return nameOf(item()) end, literal=true, w_full=true, wrap=true,
				text_size="$font.size.sm", weight="$font.weight.medium", color="$text.primary" },
			S.caption(function() return S.status(item()) .. " · " .. S.elapsed(item()) end),
			S.caption(function() return S.timing(item()) end),
		}
	end
	local applied, requested, restoring, previous, followed, lastFocus, wasPlaying
	local chosen,chosenLimit
	local function listKey(m)
		return table.concat({m.query or "",m.filter or "",m.status_filter or "",m.host or "",m.actor or "",tostring(m.ranked)},"\0")
	end
	ui.effect(function()
		local m = c.data()
		local first = m.offset or 0
		local y = scroll:get()
		local key=listKey(m)
		if key~=previous then
			previous,applied,requested=key,nil,nil
			leave()
		end
		-- A seek, resize, zoom or resume can target the same step again.
		-- A wheel request only changes the slice and keeps its pixel offset.
		local replay=m.replay or {}
		local playhead=m.playhead_index
		local target=if playhead then math.clamp(top(playhead)-(viewportHeight()-height)/2,0,maxScroll()) else nil
		local centered=followed and (math.abs(y-followed)<1 or restoring==followed) and chosen==m.selected
		local follow=target and (replay.focus~=lastFocus or (target~=followed and (replay.playing or wasPlaying or centered)))
		lastFocus,followed,wasPlaying=replay.focus,target,replay.playing
		if follow or replay.playing then chosen,chosenLimit=m.selected,m.limit end
		if first ~= applied or follow then
			applied = first
			if requested ~= first or follow then
				-- On resize the previous viewport may not yet be scrollable.
				-- Reposition after the new spacers and bounds are laid out.
				requested = nil
				local to = if follow then target else top(first)
				restoring = to
				ui.after(0, function()
					if not mounted or restoring ~= to then return end
					scroll:set(to)
					restoring = nil
				end)
				return
			end
			requested = nil
		end
		local index = math.clamp(math.floor(logical(y)), 0, math.max(0, count() - visible()))
		-- Keep one request in flight. Acknowledging it reevaluates this
		-- effect at the latest native offset without rewinding the gesture.
		if restoring == nil and requested == nil and index ~= first and not (m.replay or {}).playing then
			requested = index
			c.send("window", nil, index)
		end
	end)
	-- Bring the newly selected row and the start of its result into view.
	-- Keep wheel input independent once that one adjustment has settled.
	ui.effect(function()
		local m=c.data()
		local at,extra=split()
		if not m.selected then chosen=nil return end
		if extra<=0 or at==math.huge or (m.replay or {}).playing then return end
		if chosen==m.selected and ((m.replay or {}).active or chosenLimit==m.limit) then return end
		chosen,chosenLimit=m.selected,m.limit
		ui.after(0,function()
			if not mounted or m.selected~=c.data().selected or (c.data().replay or {}).playing then return end
			local y=scroll:peek()
			local startRow=(at-1)*height
			local bottom=top(at)-viewportHeight()
			if startRow<y or bottom>y then scroll:set(math.max(0,math.min(startRow,bottom))) end
		end)
	end)
	return ui.column {
		ref = box, w_full=true, min_w = 0, shrink=0, gap = 0, overflow = "hidden", relative = true,
		h = function() return S.axisHeight + viewportHeight() + (if more() then S.pagerHeight else 0) end,
		focusable = true, focus = { outline = 0 }, on_key = c.key,
		header(c, names, resultWidth),
		ui.scroll { id = "trace-rows-scroll", w_full = true, min_w = 0, offset = scroll,
			h = viewportHeight, shrink = 0,
			on_pointer_move = hover, on_hover = function(inside) if not inside then leave() end end,
			ui.column { w_full = true, gap = 0, shrink = 0,
				ui.div { shrink = 0, h = function() return top(start()) end },
				ui.each(rows, row, { key = function(r) return r.id end, w_full = true, gap = 0 }),
				ui.div { shrink = 0, h = function()
					return math.max(0,top(count())-top(start()+#rows:get()))
				end },
			},
		},
		ui.show(more, function()
			return ui.row { w_full = true, h = S.pagerHeight, items = "center", px = "$space.2", gap = "$space.1",
				S.action("page-up", "alt-arrow-up", "Previous rows", function() page(math.min(-1,math.floor(logical(scroll:get()-viewportHeight()))-(c.data().offset or 0))) end),
				S.caption(function()
					local total = c.data().total or 0
					local y = scroll:get()
					local at,extra = split()
					local first = if extra>0 and y>=at*height and y<at*height+extra then at else math.floor(logical(y))+1
					local last = math.min(total, math.ceil(logical(y+viewportHeight())))
					return math.clamp(first,1,math.max(1,last)) .. "–" .. last .. " of " .. total
				end, nil, true),
				S.action("page-down", "alt-arrow-down", "Next rows", function() page(math.max(1,math.floor(logical(scroll:get()+viewportHeight()))-(c.data().offset or 0))) end),
			}
		end),
		ui.show(function() return underPointer() ~= nil end, tip),
	}
end

return function(c)
	return ui.column {w_full=true, min_w=0, shrink=0,
		on_wheel=function() return c.page().inline==true end,
		lanes(c),
		ui.show(function() return (c.data().total or 0)==0 end,function()
			return ui.row {w_full=true,items="center",p="$space.3",gap="$space.1",
				S.caption(function()
					if c.data().ranked then return "No recorded durations match." end
					if c.filtering() then return "No matching steps in the loaded range." end
					return "No recorded step yet at this position."
				end,nil,true),
				ui.show(function() return c.filtering() or c.data().ranked end,function()
					return S.chip("clear","Show all",c.reset)
				end)}
		end)}
end
