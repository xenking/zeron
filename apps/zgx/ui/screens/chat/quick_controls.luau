-- The actions under Zeron's editor are bound to one tab. Replacing the owner
-- also dismisses any open menu, even when two hosts share a session ID.
local ds = require("@ds")
local Dropdown = require("@ds/dropdown")
local Routes = require("@app/screens/chat/routes")
local Skills = require("@app/screens/chat/skills")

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

local function effort(c)
	local function choices()
		local j, list = c.j(), {}
		for _, value in ipairs(Routes.efforts(j)) do
			table.insert(list, { value = "effort/" .. value, label = name(value),
				icon = Menu.icon(value), icon_color = Menu.ink(value), tag = if j.effort == value then "✓" else nil })
		end
		for _, value in ipairs(Routes.speeds(j)) do
			table.insert(list, { value = "speed/" .. value, label = name(value),
				icon = if j.speed == value then "check" else "fast-tier" })
		end
		return list
	end
	local function label() return name(c.j().effort or c.j().speed or "default") end
	local function hint() return "Effort & speed · " .. label() end
	return ui.show(function() return not Routes.blocked(c.j()) and #choices() > 0 end, function()
		local value = ui.use_state(nil)
		return Dropdown {
			resize = { id = "effort-resize", label = "Resize effort and speed" },
			label = "Effort & speed", value = value, items = choices, search = false, width = 195,
			placement = c.place, keep_open = true,
			trigger = function(menu)
				return chip("composer-effort", hint, menu.toggle, ds.Icon { name = function() return if #Routes.efforts(c.j()) == 0 then "fast-tier" else Menu.icon(c.j().effort) end, size = 15,
					color = function() return Menu.ink(c.j().effort) end },
					ui.show(function() return c.width() >= 416 end, ui.text { label, max_w = 70, truncate = true }))
			end,
			on_choose = function(key)
				value:set(nil)
				local kind, option = string.match(key, "^(%w+)/(.*)$")
				local j = c.j()
				if kind == "effort" and j.effort ~= option and table.find(Routes.efforts(j), option) then
					c.cmd("effort", { effort = option })
				elseif kind == "speed" and j.speed ~= option and table.find(Routes.speeds(j), option) then
					c.cmd("speed", { mode = option })
				end
			end,
		}
	end)
end

local function model(c, picker)
	local function caption(compact)
		local j = c.j()
		local function name(id)
			return if compact then Routes.model_label(id) else id or "Jcode"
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
		return ds.Button {
			id = "composer-model", label = "Model", tooltip = hint, size = "xs", tone = "ghost",
			gap = "$space.1", px = "$space.1", on_click = menu.toggle, color = "$text.secondary",
			ui.show(function() return Routes.blocked(c.j()) ~= nil end, ds.Icon { name = "danger-triangle", color = "$warning", size = 14 }),
			ui.presence(mark, function(provider) return ds.Mark { name = provider, bare = true, size = 14 } end),
			ui.show(function() return c.width() >= 255 end, ui.text {
				label, truncate = true, max_w = function() return math.clamp(c.width() - 230, 40, 164) end,
			}),
			ui.show(function() return c.j().speed == "fast" end, ds.Icon { name = "fast-tier", size = 13 }),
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
				if j.pending_model then
					local model = Routes.model_label(j.pending_model)
					return "Offline · " .. model .. (if j.effort then " · " .. name(j.effort) else "")
				end
				return label .. " · Offline"
			end
			local function hosts() show("Hosts") end
			if owner == "disconnected" then
				return chip("composer-host", host, hosts,
					ds.Icon { name = function() return if (adapter.state:get().j or {}).online then "monitor" else "wifi-off" end, size = 14 },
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
				require("@app/screens/chat/quick_context")(c, chip),
				modes.control(c, chip),
				effort(c),
				ui.show(function()
					return Skills.available(j()) or has("session_context_breakdown")
						or j().prompt_tokens ~= nil or j().budget ~= nil or #Routes.efforts(j()) > 0 or #Routes.speeds(j()) > 0
				end, ui.div { w = 1, h = 13, mx = "$zeron.space.hair", bg = "$border.strong" }),
				chip("composer-host", host, hosts, ds.Icon { name = "monitor", size = 15 }),
				routing(c, chip),
				ui.show(function() return j().session_id ~= nil or has("draft_model_catalog") end, function()
					return model(c, picker)
				end),
			}
		end)
	end
end
