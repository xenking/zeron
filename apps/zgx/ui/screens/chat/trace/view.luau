-- Mount only on the focused leaf of the stock split tree. Replay has a
-- separate signal so the chat store and composer are never its clock.
local ds = require("@ds")
local Tip = require("@ds/tooltip")
local route = require("@app/screens/shell/route")
local S = require("@app/screens/chat/trace/style")
local controls = require("@app/screens/chat/trace/controls")
local chart = require("@app/screens/chat/trace/chart")
local model = ui.shared("astra.trace", {})
local desktop = ui.shared("astra", {})
local panel = ui.shared("astra.panel", "")
local M = {}

local function fire(token, action, id, value, scope, limit)
	if not token or token ~= desktop:peek().token then return end
	ui.invoke("astra", { token = token, op = "trace", arg = {
		action = action, id = id, value = value, scope = scope, inline = action == "open_turn" and value == true,
		limit = limit, keep_selection = limit ~= nil,
	} })
end
local function current()
	local p = model:get()
	return if p.token and p.token == desktop:get().token then p else {}
end
local function send(action, id, value)
	local p = current()
	fire(p.token, action, id, value, p.scope)
end
local function back()
	local p = current()
	if not p.open then return false end
	if (p.data or {}).can_back then send("back")
	elseif ((p.data or {}).replay or {}).active then send("live")
	else send("close") end
	return true
end

function M.key(e)
	local p = current()
	if not p.open or e.cmd or e.alt or e.meta or e.ctrl then return false end
	if e.key == "Escape" then return back() end
	if e.editing or p.inline then return false end
	local shortcuts = { ArrowUp = "previous", ArrowDown = "next", Home = "fit", End = "now" }
	local trigger = shortcuts[e.key]
	if trigger then send(trigger) return true end
	if e.key == "ArrowLeft" or e.key == "ArrowRight" then
		local d = (p.data or {}).detail
		if d and (d.children or 0) > 0 and d.collapsed == (e.key == "ArrowRight") then
			send("toggle", d.id)
		elseif d and d.parent and e.key == "ArrowLeft" and d.parent ~= p.data.turn then
			send("select", d.parent)
		else
			local a = (p.data or {}).axis or {}
			send("pan", nil, (a.pan or 0) + (if e.key == "ArrowLeft" then -0.12 else 0.12))
		end
		return true
	end
	return false
end

local function frameKey()
	local p = current()
	if not p.open then return nil end
	return p.token .. "/" .. (p.scope or (p.data or {}).turn or p.mode or "") .. "/" .. (p.status or "ready")
end
local function coverage(p)
	local m = p.data or {}
	local marks = {}
	if p.earlier or m.earlier then table.insert(marks, "Loaded range") end
	if m.coverage == "live_only" then table.insert(marks, "Live events only")
	elseif (p.mode ~= "workflow" and m.coverage == "partial") or (p.workflow or {}).partial then
		table.insert(marks, "Partial history")
	end
	return table.concat(marks, "  ·  ")
end

local function heading()
	local function context()
		local p = current()
		if p.mode == "workflow" then return "" end
		local parts = { p.name or "Session" }
		if p.host and p.host ~= "" then table.insert(parts, p.host) end
		local range = coverage(p)
		if range ~= "" then table.insert(parts, range) end
		return table.concat(parts, "  ·  ")
	end
	return ui.row { grow = 1, basis = 0, min_w = 0, items = "center", gap = "$space.3",
		ui.text { id = "trace-title", function()
			local mode = current().mode
			return if mode == "workflow" then "Work  /  Workflow timeline"
				elseif mode == "session" then "Chat  /  Session timeline" else "Chat  /  Turn timeline"
		end, literal = true, shrink = 0, color = "$text.primary", text_size = "$font.size.sm", weight = "$font.weight.medium" },
		ui.text { id = "trace-context", context, literal = true, min_w = 0, truncate = true,
			tooltip = Tip.of(context), color = "$text.secondary", text_size = "$font.size.xs" },
	}
end

local function workflowInfo(c, summary)
	local function source()
		local p = c.page()
		local w = p.workflow or {}
		local marks = {}
		local function add(v) if v ~= nil and v ~= "" then table.insert(marks, tostring(v)) end end
		add(w.rig)
		if w.host ~= w.rig then add(w.host) end
		if w.version then add("Version " .. w.version) end
		if w.status~="completed" and w.status~="succeeded" then add(w.status) end
		if w.creator then add("Started by " .. w.creator) end
		add(coverage(p))
		return table.concat(marks, "  ·  ")
	end
	-- Show each packet once. Keep blockers at the front even on a narrow pane.
	local expanded = ui.use_state(false)
	local function limit() return if c.width() < 640 then 1 else 3 end
	local branches = ui.computed(function()
		local w = c.page().workflow or {}
		local rows, blocked = {}, {}
		for _, b in ipairs(w.blockers or {}) do
			blocked[b.id] = true
			table.insert(rows, { id = b.id, field = "blockers", text = b.label })
		end
		for _, step in ipairs(w.active or {}) do
			if not blocked[step.id] then
				local text = (step.owner or "Unassigned") .. "  ·  " .. (step.step or "Current step")
				if step.state and step.state ~= w.status then text ..= "  ·  " .. step.state end
				table.insert(rows, { id = step.id, field = "active", text = text })
			end
		end
		return rows
	end)
	local shown = ui.computed(function()
		local all = branches:get()
		if expanded:get() or #all <= limit() then return all end
		return table.move(all, 1, limit(), 1, {})
	end)
	local function links()
		return ui.row { w_full = true, min_w = 0, gap = "$space.1", items = "start",
			ui.each(shown, function(step, _, item)
				local function text() return (item:get() or step).text end
				return S.chip("branch-" .. step.field .. "-" .. step.id, text, function()
					expanded:set(false)
					c.send("reveal", step.id)
				end, nil, if step.field == "blockers" then "$zeron.tone.warning.ink" else "$text.secondary", text)
			end, { key = function(s) return s.field .. s.id end, grow = 1, basis = 0, min_w = 0, direction = "row", flex_wrap = true, gap = "$space.1" }),
			ui.show(function() return #branches:get() > limit() end, function()
				return S.chip("branches", function()
					return if expanded:get() then "Show less" else "All " .. tostring(#branches:get()) .. " branches"
				end, function() expanded:set(not expanded:peek()) end, nil, "$zeron.tone.accent.ink")
			end),
		}
	end
	return ui.column { ref = summary, w_full = true, min_w = 0, gap = "$space.1", pb = "$space.2",
		ui.text { function()
			local w = c.page().workflow or {}
			if not w.instance or w.name == w.instance then return w.name or "Workflow" end
			return (w.name or "Workflow") .. "  /  " .. w.instance
		end, literal = true, w_full = true, truncate = true, color = "$text.primary", text_size = "$font.size.lg", weight = "$font.weight.semibold" },
		S.text(source, "$text.secondary"),
		ui.show(function() return #branches:get() > 0 end, links),

	}
end

local function content(inline, viewport)
	local ref, toolbar, summary, footer = ui.ref(), ui.ref(), ui.ref(), ui.ref()
	local p = current()
	local expected = frameKey()
	local function bound() return if frameKey() == expected then current() else {} end
	local function data() return bound().data or {} end
	local function event(name,id,value)
		if frameKey() == expected then fire(p.token,name,id,value,p.scope) end
	end
	local function filtering()
		local m = data()
		return (m.status_filter or "all")~="all" or (m.query or "") ~= "" or (m.filter or "all") ~= "all" or m.actor ~= nil or m.host ~= nil
	end
	local c = { page = bound, data = data, send = event, key = M.key, filtering = filtering, showUsage = ui.use_state(false),
		width = function() return ref.width or 0 end }
	-- Measure the pane, never the row list whose height we are changing.
	-- Expanded details are measured inside the scroll node.
	local transportBox = ui.ref()
	local requested
	ui.effect(function()
		local page, width = bound(), c.width()
		local m = page.data
		if not page.open or not m or not m.limit or (page.inline == true) ~= inline or width <= 0 then return end
		local h = if viewport then viewport.height or 0 else 0
		if not inline and h <= 0 then return end
		local limit = 10
		if not inline then
			-- The scroll viewport already excludes the title. Measure controls
			-- separately so wrapping, filters and usage can change their height
			-- without feeding back changes to the event list itself.
			local controlsHeight = toolbar.height or 0
			if controlsHeight <= 0 then return end
			-- 16px vertical padding, two panel borders and the footer gap.
			local room = h - (transportBox.height or 0) - controlsHeight - (footer.height or 0) - 26 - S.axisHeight - S.pagerHeight
			if page.mode == "workflow" then room -= (summary.height or 0) + 8 end
			limit = math.clamp(math.floor(room / S.rowHeight), 4, 100)
		end
		if m.limit == limit then
			requested = nil
		elseif requested ~= limit then
			requested = limit
			fire(p.token, "window", nil, m.offset or 0, p.scope, limit)
		end
	end)
	local function empty()
		local s, d = bound(), data()
		if s.status == "loading" then return "Loading session history…" end
		if s.status == "offline" then return "Offline. Reconnect to the original host to load this history." end
		if d.coverage == "unavailable" then return "Trace is not supported by this source." end
		if (d.replay or {}).active then return "No recorded event yet at this position." end
		if d.turn then return "No recorded steps for this turn in the loaded range." end
		return "No recorded steps in the loaded history."
	end
	-- Coverage belongs in the title. Keep internal collection diagnostics out
	-- of the reading surface, but preserve actionable navigation errors.
	local function note() return bound().notice or "" end
	local top, transport = controls(c)
	return ui.column { ref = ref, w_full = true, min_w = 0, gap = "$space.2",
		if not inline and p.mode == "workflow" then workflowInfo(c, summary) else nil,
		ui.show(function() return note() ~= "" end, function()
			return S.text(note,"$text.secondary")
		end),
		ui.show(function() return bound().status == nil end, function()
			return ui.column { w_full = true, min_w = 0, rounded = "$radius.lg", overflow = "hidden",
				border = 1, border_color = "$border",
				ui.column { ref = toolbar, w_full = true, min_w = 0, shrink = 0, top, S.rule() },
				ui.show(function() return (data().total or 0)>0 or filtering() or data().ranked or (data().replay or {}).active end, function() return chart(c) end),
				ui.column { ref=transportBox, w_full=true, ui.show(function() return (data().replay or {}).limit_ms and data().replay.limit_ms > 0 end,S.rule),transport },
			}
		end),
		ui.show(function() return not filtering() and not data().ranked and not (data().replay or {}).active and (data().total or 0) == 0 end, function()
			return ui.column { w_full = true, p = "$space.3", gap = "$space.2",
				S.text(empty, "$text.secondary"),
				ui.show(function() return bound().status == "offline" end, function()
					return ds.Button { "Reconnect", size = "sm", tone = "secondary", on_click = function()
						if frameKey() == expected then ui.invoke("astra", {token = p.token, op = "connect", arg = {}}) end
					end }
				end),
			}
		end),
		ui.row { ref = footer, w_full = true, gap = "$space.1", items = "center", flex_wrap = true,
			ui.show(function() return bound().earlier == true end, function()
				return S.chip("load", "Load earlier messages", function()
					if frameKey() == expected then ui.invoke("astra", {token=p.token, op="command", arg={kind="earlier"}}) end
				end)
			end),
			ui.show(function() return bound().mode == "turn" end, function()
				return S.chip("session", "Session trace  →", function() event("session") end)
			end),
		},
	}
end

function M.expanded()
	local p = current()
	return p.open == true and not p.inline and route.current:get().name ~= "settings"
end
function M.overlay()
	local function visible()
		local p = current()
		if not p.open or p.inline or route.current:get().name == "settings" then return nil end
		return frameKey()
	end
	return ui.overlay { absolute = true, left = 0, right = 0, bottom = 0, top = 0, pointer_events = "none",
	ui.show(function() return visible() ~= nil end, function()
		local ref, viewport = ui.ref(), ui.ref()
		return ui.column {
			id = "trace-page", absolute = true, left = 0, right = 0, bottom = 0, top = 0,
			pointer_events = "auto", focusable = true, bg = "$zeron.inset.bg", ref = ref,
			on_mount = function(el) el:focus() end,
			ui.row { w_full = true, items = "center", gap = "$space.2", px = "$space.3", h = 35, shrink = 0,
				S.action("back", "arrow-left", "Back  Esc", back),
				heading(),
				ui.show(function() return current().mode=="workflow" end, function()
					return S.action("refresh","refresh","Refresh workflow",function()send("refresh")end)
				end),
				ui.show(function() return current().mode=="turn" and (ref.width or 0) >= 630 end, function()
					return S.action("inline","collapse-arrows","Show above reply",function()send("inline")end)
				end),
				S.action("close", "close", "Close timeline", function() send("close") end),
			},
			S.rule(),
			ui.scroll { id = "trace-page-scroll", ref = viewport, w_full = true, grow = 1, basis = 0, min_h = 0,
				ui.column { w_full = true, min_w = 0, px = "$space.2", py = "$space.2",
					ui.presence(visible, function() return content(false, viewport) end, { w_full = true }),
				},
			},
		}
	end) }
end

local function summary(t)
	local status = t.status
	local duration = if t.duration_ms then S.time(t.duration_ms) else nil
	local lead = if status == "succeeded" then (if duration then "Worked for " .. duration else "Worked")
		elseif status == "unknown" then "Turn trace" else S.status(t)
	local parts = {lead}
	if status ~= "succeeded" and duration then table.insert(parts, duration) end
	if status == "running" and (t.tools or 0)>0 then table.insert(parts, S.count(t.tools, "tool"))
	elseif (t.steps or 0)>0 then table.insert(parts, S.count(t.steps, "step")) end
	if (t.agents or 0)>0 then table.insert(parts, S.count(t.agents, "subagent")) end
	return table.concat(parts,"  ·  ")
end

function M.workLabel(m)
	local t, work = m.trace or {}, m.work
	local ms = t.duration_ms or work.duration_ms
	if t.status == "failed" or t.status == "interrupted" or t.status == "cancelled" then
		return S.status(t) .. (if ms then " after " .. S.time(ms) else "")
	end
	if not ms then return S.count(work.count, "step") end
	return "Worked for " .. S.time(if ms >= 60000 then math.floor(ms / 1000) * 1000 else ms)
end

function M.row(state)
	local ref = ui.ref()
	local function t() return state:get().trace or {} end
	local function active()
		local m = state:get()
		return (m.trace ~= nil or m.work ~= nil) and m.trace_owner == desktop:get().token
	end
	local function inline()
		local p = current()
		return active() and t().turn and p.inline and p.open and (p.data or {}).turn == t().turn
	end
	local function open()
		if not active() or not t().turn then return end
		if inline() then send("close") return end
		fire(state:peek().trace_owner, "open_turn", t().turn, ((ref:peek() or {}).width or 0) >= S.inlineWidth)
	end
	return ui.show(active, function()
		local work = state:peek().work
		local first = t().turn or (work and work.id)
		local function label()
			if work then return M.workLabel(state:get()) end
			return if inline() then "Hide steps" else summary(t())
		end
		local function toggle()
			if not active() then return end
			if not work then open() return end
			if inline() then send("close") end
			require("@app/screens/chat/display_mode").toggle_work(work.key)
		end
		return ui.column { id="trace-anchor-" .. first, ref = ref, w_full = true, gap = "$space.1",
			pb = if work then 0 else "$space.1", min_w = 0,
			ui.row { w_full = true, min_w = 0, items = "center", gap = "$space.1",
				ui.button { id = (if work then "turn-work-" else "turn-trace-") .. first, label = label,
					h = 24, gap = "$space.1", min_w = 0, px = 0, py = 0, items = "center",
					rounded = "$radius.sm", hover = { bg = "$hover" }, bg = "#00000000",
					on_click = toggle, cursor = "pointer", tooltip = require("@ds/tooltip").of(function() return if work and not t().turn then "Show work" else "Turn timeline" end),
					ui.text { label, literal=true, text_size="$font.size.sm", color="$text.secondary", min_w=0, truncate=true },
					ds.Icon { name = function()
						local expanded = if work then (state:get().work or {}).expanded else inline()
						return if expanded then "alt-arrow-down" else "alt-arrow-right"
					end, size = 13, color = "$text.secondary" },
				},
				if work and t().turn then ds.IconButton { id = "turn-trace-" .. first,
					icon = "clock-circle", label = "Turn timeline", tooltip = "Turn timeline",
					w = 24, h = 24, size = "sm", tone = "quiet", on_click = open, lit = inline } else nil,
				ui.show(function() return not inline() and (t().failures or 0) > 0 end, function()
					return S.chip("failed-" .. first, function() return t().failures .. " failed" end, function()
						if not inline() then open() end
						fire(state:peek().trace_owner, "status", nil, "failed")
					end, nil, "$danger")
				end),
			},
			ui.show(inline, function()
				return ui.presence(frameKey, function() return content(true) end, { w_full = true })
			end),
		}
	end)
end

function M.entry()
	return ui.show(function() return (desktop:get().j or {}).session_id ~= nil end, function()
		return S.action("open", "clock-circle", "Session trace", function() fire(desktop:peek().token, "open_session") end)
	end)
end

function M.navigation()
	local function button(key, text, action)
		return ui.show(function() local p = current() return not p.open and p[key] == true end, function()
			return S.chip(action, text, function() send(action) end, nil, "$zeron.tone.accent.ink")
		end)
	end
	return ui.row { w_full = true, min_w = 0, gap = "$space.1", items = "center", flex_wrap = true,
		button("return_flow","←  Workflow trace","return_flow"),
		button("return_chat","←  Parent trace","return_chat"),
		button("resume",function() return if current().resume_session then "←  Session trace" else "←  Turn trace" end,"resume"),
		ui.show(function() local p = current() return not p.open and p.notice ~= nil end, function()
			return S.caption(function() return current().notice or "" end, "$danger")
		end),
	}
end

function M.workflow()
	local s = desktop:peek()
	if not s.managed then return end
	panel:set("OpenRig")
	fire(s.token, "workflow")
end
function M.work_visible()
	return current().mode == "workflow"
end
function M.install()
	local wasWork, previous = false, nil
	ui.effect(function()
		local p = current()
		local s = desktop:get()
		if not p.token then return end
		if wasWork and p.mode ~= "workflow" and previous == p.token and (s.rig or {}).section ~= "" then
			panel:set("OpenRig")
		end
		if p.mode=="workflow" and panel:peek()=="OpenRig" then panel:set("") end
		previous, wasWork = p.token, p.mode=="workflow"
		if p.jump then
			local jump = p.jump
			ui.after(0, function()
				if desktop:peek().token == p.token then require("@app/screens/chat/markers").reveal(p.token, jump) end
			end)
		end
	end)
	ui.effect(function()
		local p = current()
		local visible = route.current:get().name ~= "settings"
		if p.open and p.token and p.token == desktop:peek().token and p.suspended == visible then
			fire(p.token,"visibility",nil,visible,p.scope)
		end
	end)
end
return M
