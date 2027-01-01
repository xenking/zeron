-- Both entry points use the same runtime identity, policy and account cards.
local ds = require("@ds")
local Dropdown = require("@ds/dropdown")
local Accounts = require("@app/screens/chat/accounts")
local Routes = require("@app/screens/chat/routes")

local function priority(a)
	return if a.active then 1 elseif a.pinned then 2 elseif a.available then 3 else 4
end

local function key(a)
	-- Rebuild the interactive header when switching to or from read-only.
	return (if a.can_switch and not a.pinned then "account/" else "limits/") .. a.key
end

local function badges(current)
	local function a() return current() or {} end
	local function other()
		local v = a()
		if v.plan and v.plan ~= "In use" and v.plan ~= "Pinned" and v.plan ~= "Server" then return v.plan end
		if not v.account then return nil end
		-- A credential in use can be excluded from the next turn. Its
		-- reason below names that model, so avoid two conflicting badges.
		if not v.available and not v.active and not v.pinned then return "Unavailable" end
		if not v.active and not v.pinned then return "Available" end
	end
	return ui.row { items = "center", gap = "$space.2", shrink = 0,
		ui.show(function() return a().active == true end, function()
			return ui.row { items = "center", gap = "$space.1",
				ui.div { w = 6, h = 6, rounded = "$radius.full", bg = "$success" },
				ui.text { "In use", text_size = "$font.size.sm", weight = "$font.weight.semibold", color = "$zeron.tone.success.ink" },
			}
		end),
		ui.show(function() return a().pinned == true end, function()
			return ui.text { function() return if a().plan == "Server" then "Server pin" else "Pinned" end,
				text_size = "$font.size.sm", weight = "$font.weight.semibold", color = "$zeron.tone.accent.ink" }
		end),
		ui.show(function() return other() ~= nil end, function()
			return ui.text { function() return other() or "" end, text_size = "$font.size.sm", color = "$text.secondary" }
		end),
		ui.show(function() return a().can_switch and not a().pinned end, function()
			return ui.div { px = "$space.2", py = "$zeron.space.hair", rounded = "$radius.md", bg = "$zeron.menu.selected",
				ui.text { "Pin", text_size = "$font.size.sm", color = "$text.primary" } }
		end),
	}
end

return function(c, chip)
	local rows = ui.computed(function()
		local accounts = Routes.accounts(c.j())
		for i, a in ipairs(accounts) do a.order = i end
		table.sort(accounts, function(a, b)
			local x, y = priority(a), priority(b)
			return if x == y then a.order < b.order else x < y
		end)
		return accounts
	end)
	local function choices()
		local j, list = c.j(), {}
		if j.pending_model or j.route_blocked then
			if not j.session_id then
				table.insert(list, { value = "reset", label = "Use server defaults", icon = "restart" })
			elseif j.pending_model and c.has("queued_model_switch_v1") then
				table.insert(list, { value = "reset", label = "Cancel switch", icon = "close",
					description = "Next turn · " .. j.pending_model })
			end
		end
		local accounts = rows:get()
		if (#accounts > 0 or j.route_pin or j.pending_account) and Accounts.exact(j) and not (j.session_id and j.pending_model) then
			local automatic = not j.pending_account and not j.route_pin and not (j.route_decision or {}).pending
			local can_switch = not automatic and Accounts.can_pick(j)
			local mode = if automatic then "Enabled" elseif j.route_pin and j.route_pin.scope == "server"
				then "Server pin" elseif j.running then "After this turn" elseif can_switch then "Switch to auto" else "Unavailable"
			table.insert(list, { value = "auto", label = "Auto account", icon = "routing",
				hint = mode, hint_when_found = true,
				disabled = not can_switch })
		end
		for _, a in ipairs(accounts) do
			local name = a.name
			if string.lower(name) ~= string.lower(a.provider) then name = Accounts.mask(a.provider) .. " · " .. name end
			table.insert(list, { value = key(a), label = name, mark = Routes.mark(a.provider, j.model),
				description = a.reason or (if not Accounts.exact(j) and a.info then Accounts.mask(a.info) else nil),
				details = true, disabled = not a.can_switch or a.pinned == true })
		end
		return list
	end
	local function account(value)
		for _, a in ipairs(rows:get()) do
			if key(a) == value then return a end
		end
	end
	local function label()
		local j = c.j()
		if j.pending_model and j.session_id then return "Next turn · " .. j.pending_model end
		return if Accounts.exact(j) then "Routing & limits · " .. Accounts.state(j) else "Account limits"
	end
	local function trigger(menu)
		require("@app/screens/chat/agent_menu").bind("Accounts", menu, c.active)
		return chip("composer-routing", label, menu.toggle,
			ds.Icon { name = function()
				local j = c.j()
				return if j.session_id and j.pending_model then "clock-circle" else "routing"
			end, size = 15 })
	end
	local function warnings()
		local j, lines = c.j(), {}
		for _, warning in ipairs((j.route_decision or {}).warnings or {}) do table.insert(lines, warning) end
		for _, issue in ipairs((j.routing or {}).problems or {}) do table.insert(lines, issue) end
		return Accounts.mask(table.concat(lines, " · "))
	end
	local function popup(back, close, height)
		local search, previous = ui.ref(), ui.ref()
		local function leading()
			return ds.Button { id = "routing-back", ref = previous, label = "Back to models", tooltip = "Back to models · Esc",
				size = "xs", tone = "ghost", gap = "$space.1", on_click = back,
				on_key = function(e)
					if e.key == "Tab" and search:peek() then search:peek():focus() return true end
					return false
				end,
				ds.Icon { name = "arrow-left", size = 14 }, "Models" }
		end
		local footer = ui.ref()
		return Dropdown {
			embedded = back ~= nil, on_escape = back, search_ref = search,
			tab_target = if back then previous else nil,
			search_leading = if back then leading() else nil,
			label = "Routing & limits", value = ui.use_state(nil), items = choices, search = "Search accounts or providers",
			resize = { id = "routing-resize", label = "Resize routing list", chrome = 53,
				initial = if height then height - 37 else 363, fill = back ~= nil,
				footer_height = function() return footer.height or 0 end },
			width = function()
				local width = (ui.window.size:get() or {}).width or 760
				return math.min(560, width - 24, math.max(360, width * 0.55))
			end, placement = c.place, trigger = if back then nil else trigger,
			frame = function(list)
				return ui.column { id = "routing-page", w_full = true, list,
					ui.column { ref = footer, w_full = true,
						ui.show(function() return warnings() ~= "" end, function()
							return ds.Text { warnings, w_full = true, wrap = true, style = "caption", tone = "secondary", p = "$space.2" }
						end),
						Accounts.refresh(c, "route-refresh-usage") } }
			end,
			wrap_item = function(item, button)
				if item.value == "auto" and item.disabled then
					-- A policy already in effect is status, not a dimmed action.
					return ui.row { role = "option", label = item.label, disabled = true,
						h = 28, w_full = true, px = "$space.2", gap = "$space.2", items = "center",
						ds.Icon { name = "routing", size = 16, color = "$text.secondary" },
						ui.text { item.label, grow = 1, color = "$text.primary", text_size = "$font.size.md" },
						ui.text { item.hint, color = if item.hint == "Enabled" then "$zeron.tone.success.ink" else "$text.secondary",
							text_size = "$font.size.sm", weight = "$font.weight.medium" },
					}
				end
				if not item.details then return button end
				local function current() return account(item.value) end
				-- Switching is disabled independently of access to quota data.
				if item.disabled then
					local function reason()
						local v = current()
						if not v then return nil end
						return v.reason or (if not Accounts.exact(c.j()) and v.info then Accounts.mask(v.info) else nil)
					end
					button = ui.column { w_full = true, px = "$space.3", pt = "$space.2", gap = "$space.1",
						role = "option", label = function()
							local why = reason()
							return item.label .. (if why then " · " .. why else "")
						end,
						ui.row { w_full = true, items = "center", gap = "$space.2",
							if item.mark then ds.Mark { name = item.mark, size = 15, bare = true } else nil,
							ui.text { item.label, grow = 1, min_w = 0, wrap = true, text_size = "$font.size.md",
								weight = "$font.weight.medium", color = "$text.primary" },
							badges(current),
						},
						ui.show(function() return reason() ~= nil end, function()
							return ui.text { function() return reason() or "" end,
								w_full = true, wrap = true, color = "$text.secondary", text_size = "$font.size.sm" }
						end),
					}
				end
				return Accounts.card(current, button)
			end,
			trailing_item = function(item)
				if item.value == "auto" and not item.disabled then
					return ui.text { item.hint, color = "$text.secondary", text_size = "$font.size.sm", weight = "$font.weight.medium" }
				end
				if item.details and not item.disabled then return badges(function() return account(item.value) end) end
			end,
			on_open = function() c.cmd("models") end,
			on_choose = function(value)
				if not c.active() then return end
				for _, choice in ipairs(choices()) do
					if choice.value ~= value or choice.disabled then continue end
					if value == "reset" then c.cmd("cancel_model")
					elseif value == "auto" then c.cmd("route")
					else
						local a = account(value)
						if a and a.route then c.cmd("route", Accounts.request(c.j(), a.route)) end
					end
					if close then close() end
					return
				end
			end,
		}
	end
	c.can_route = function() return #choices() > 0 end
	c.route_page = popup
	return ui.show(c.can_route, function() return popup() end)
end
