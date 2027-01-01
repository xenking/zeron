-- The actions under Zeron's editor are bound to one tab. Replacing the owner
-- also dismisses any open menu, even when two hosts share a session ID.
local ds = require("@ds")
local Dropdown = require("@ds/dropdown")
local Routes = require("@app/screens/chat/routes")

local function chip(id, label, click, ...)
	return ds.Button {
		id = id, label = label, tooltip = label, on_click = click,
		size = "xs", tone = "ghost", gap = "$space.1", px = "$space.1", min_w = 24,
		color = "$text.tertiary", ...,
	}
end

local Menu = require("@app/screens/chat/model_menu")
local routing = require("@app/screens/chat/account_menu")
local name = Menu.name

local function quick(c, kind)
	local speed = kind == "speed"
	local label = if speed then "Speed" else "Reasoning effort"
	local function available()
		return if speed then Routes.speeds(c.j()) else Routes.efforts(c.j())
	end
	local function current()
		if speed then return c.j().speed or "standard" end
		return c.j().effort or "default"
	end
	local function icon(v) return if speed then Menu.bolt(v) else Menu.icon(v) end
	local function title(v) return if speed then Menu.speedName(v) else name(v) end
	local function ink(v)
		if speed then return if v == "standard" then "$text.tertiary" else "$warning" end
		return Menu.ink(v)
	end
	local function choices()
		local rows = {}
		local choices = available()
		-- Keep an explicit reset only for a withdrawn paid tier.
		if speed and table.find(choices, current()) then choices = Routes.speed_toggles(c.j()) end
		for _, v in ipairs(choices) do
			table.insert(rows, { value = v, label = title(v),
				hint = if speed then title(v) else nil, hint_when_found = true,
				tag = if speed and current() == v then "Turn off" elseif speed and Routes.unverified(c.j(), v) then "Paid · Unverified" else nil,
				icon = if speed and v == "standard" then "action-play" else icon(v), icon_color = ink(v) })
		end
		return rows
	end
	local function hint()
		if not speed then return Menu.effortHint(c.j()) end
		local actual = c.j().reported_speed
		local observed = if actual and actual ~= current() then " · Last reply " .. title(actual) else ""
		return label .. " · " .. title(current()) .. observed
	end
	return ui.show(function()
		if Routes.blocked(c.j()) then return false end
		if speed then return current() ~= "standard" end
		return #available() > 0
	end, function()
		local value = ui.use_state(current())
		ui.effect(function()
			local v = current()
			if value:peek() ~= v then value:set(v) end
		end)
		return Dropdown {
			resize = { id = kind .. "-resize", label = "Resize " .. string.lower(label) },
			label = label, value = value, items = choices, search = false, width = function() return if not speed and current() == "persistent" and c.j().persistent_budget then 322 else 184 end,
			frame = if speed then nil else function(list)
				return ui.column { w_full = true, list, ui.div { w_full = true, px = "$space.2", Menu.duration(c, "effort") } }
			end,
			placement = c.place, keep_open = not speed,
			on_open = function()
				local j = c.j()
				if not speed and j.session_id and j.effort == "persistent" and not j.running
					and not j.persistent_budget and c.has("persistent_budget_v1") then c.cmd("models") end
			end,
			trigger = function(menu)
				require("@app/screens/chat/agent_menu").bind(if speed then "Speed" else "Effort", menu, function()
					return c.active() and (not speed or Routes.show_speed(c.j()))
				end)
				return ds.Button {
					id = "composer-" .. kind, label = hint, on_click = menu.toggle,
					disabled = function() return speed and not Routes.show_speed(c.j()) end,
					size = "xs", tone = "ghost", px = "$space.1", min_w = 24,
					tooltip = ui.show(function() return not menu.open:get() end, ds.Tooltip { hint }),
					ds.Icon { name = function() return icon(current()) end, size = 16,
						color = function() return ink(current()) end },
				}
			end,
			on_choose = function(v)
				value:set(current())
				Menu.choose(c, kind, v)
			end,
		}
	end)
end

local function model(c, picker)
	local function caption(compact)
		local j = c.j()
		local function name(id)
			if not id or id == "" then return "Choose model" end
			return if compact then Routes.model_label(id) else id
		end
		if j.session_id and j.pending_model then return name(j.model) .. " → " .. name(j.pending_model) end
		return name(j.pending_model or j.model)
	end
	local function label() return caption(true) end
	local function hint()
		local reason = Routes.blocked(c.j())
		if reason then return caption(false) .. " · " .. reason end
		if not Routes.can_switch(c.j()) then return caption(false) .. " · Model changes after this turn" end
		return caption(false) .. "   ⌘/"
	end
	local function mark()
		local j = c.j()
		if j.session_id and j.provider then return Routes.mark(j.provider, j.model) end
		if j.pending_provider then return Routes.mark(j.pending_provider, j.pending_model) end
		local id = if j.session_id then j.model else j.pending_model or j.model
		local provider
		for _, row in ipairs(j.routes or {}) do
			if row.model == id and row.available then
				if not row.provider or (provider and provider ~= row.provider) then return nil end
				provider = row.provider
			end
		end
		return Routes.mark(provider, id)
	end
	return picker(function(menu)
		require("@app/screens/chat/agent_menu").bind("Model picker", menu, c.active)
		return ds.Button {
			id = "composer-model", label = "Model", tooltip = hint, size = "xs", tone = "ghost",
			gap = "$space.1", px = "$space.1", on_click = menu.toggle, color = "$text.secondary",
			ui.show(function() return Routes.blocked(c.j()) ~= nil end, ds.Icon { name = "danger-triangle", color = "$warning", size = 14 }),
			ui.presence(mark, function(provider) return ds.Mark { name = provider, bare = true, size = 14 } end),
			ui.show(function() return c.width() >= 255 end, ui.text {
				label, truncate = true, max_w = function() return math.clamp(c.width() - 208, 44, 164) end,
			}),
			ds.Icon { name = "alt-arrow-down", size = 11 },
		}
	end, Menu.browser(c))
end

return function(adapter, modes, allowed, show)
	return function(side, width, picker)
		local function scope()
			local s = adapter.state:get()
			if not s.j or not s.j.online or s.managed or s.j.read_only then return "disconnected" end
			return s.token .. "/" .. (s.j.session_id or "")
		end
		return ui.presence(scope, function(owner)
			local function host()
				local s = adapter.state:get()
				local label = s.name or "Jcode"
				if s.j and s.j.online then return label end
				local j = s.j or {}
				if j.status == "Connecting" then return label .. " · Connecting…" end
				if j.status == "Recovering" then return label .. " · Reconnecting…" end
				if j.pending_model then
					local model = Routes.model_label(j.pending_model)
					return "Offline · " .. model .. (if j.effort then " · " .. name(j.effort) else "")
				end
				return label .. " · Offline"
			end
			local function hosts() show("Hosts") end
			if owner == "disconnected" then
				return chip("composer-host", host, hosts,
					ds.Icon { name = function()
						local j = adapter.state:get().j or {}
						return if j.online or j.status == "Connecting" or j.status == "Recovering" then "monitor" else "wifi-off"
					end, size = 14 },
					ui.text { host, max_w = function() return math.clamp(width() - 52, 72, 278) end, truncate = true })
			end
			local function j() return adapter.state:get().j or {} end
			local function has(cap) return table.find(j().capabilities or {}, cap) ~= nil end
			local function active() return owner == scope() and allowed() end
			local function cmd(op, args) if active() then adapter.cmd(op, args) end end
			local c = { j = j, state = adapter.state, width = width, cmd = cmd, active = active, has = has,
				place = { side = side, align = "end", offset = 6 } }
			return ui.row { id = "composer-controls", items = "center", justify = "end", gap = "$space.1",
				w = function() return math.max(0, width() - 28) end,
				require("@app/screens/chat/delivery").picker(c),
				require("@app/screens/chat/quick_context")(c, chip),
				modes.control(c),
				routing(c, chip),
				ui.show(function() return j().session_id ~= nil or has("draft_model_catalog") end, function()
					return ui.row { items = "center", min_w = 0, quick(c, "effort"), quick(c, "speed"), model(c, picker) }
				end),
			}
		end)
	end
end
