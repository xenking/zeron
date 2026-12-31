-- Use the same controls from the route chip and the footer of the model picker.
local ds = require("@ds")
local Dropdown = require("@ds/dropdown")
local Accounts = require("@app/screens/chat/accounts")
local Routes = require("@app/screens/chat/routes")

return function(c, chip)
	local rows = ui.computed(function()
		return Routes.accounts(c.j())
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
			table.insert(list, { value = "auto", label = "Auto account", icon = if automatic then "check" else "routing",
				disabled = not Accounts.can_pick(j) })
		end
		for _, a in ipairs(accounts) do
			local name = a.name
			if string.lower(name) ~= string.lower(a.provider) then name = Accounts.mask(a.provider) .. " · " .. name end
			table.insert(list, { value = "account/" .. a.key, label = name, mark = Routes.mark(a.provider, j.model),
				description = a.reason or (if not Accounts.exact(j) and a.info then Accounts.mask(a.info) else nil),
				details = true, disabled = not a.can_switch })
		end
		return list
	end
	local function account(key)
		for _, a in ipairs(rows:get()) do
			if "account/" .. a.key == key then return a end
		end
	end
	local function label()
		local j = c.j()
		if j.pending_model and j.session_id then return "Next turn · " .. j.pending_model end
		return if Accounts.exact(j) then "Routing & limits · " .. Accounts.state(j) else "Account limits"
	end
	c.can_route = function() return #choices() > 0 end
	c.open_routes = ui.use_state(0)
	return ui.show(c.can_route, function()
		return Dropdown {
			label = "Routing & limits", value = ui.use_state(nil), items = choices, search = "Search accounts or providers",
			resize = { id = "routing-resize", label = "Resize routing list", chrome = 94, initial = 326 },
			width = function()
				local width = (ui.window.size:get() or {}).width or 760
				return math.min(560, width - 24, math.max(360, width * 0.55))
			end, placement = c.place, open_with = c.open_routes,
			trigger = function(menu)
				require("@app/screens/chat/agent_menu").bind("Accounts", menu, c.active)
				return chip("composer-routing", label, menu.toggle,
					ds.Icon { name = function()
						local j = c.j()
						return if j.session_id and j.pending_model then "clock-circle" else "routing"
					end, size = 15 })
			end,
			frame = function(list)
				return ui.column { w_full = true, list, Accounts.refresh(c, "route-refresh-usage") }
			end,
			wrap_item = function(item, button)
				if not item.details then return button end
				local function current() return account(item.value) end
				local a = current()
				if not a then return button end
				-- Unavailable routes still have valid quotas. Only the switch
				-- action is disabled, so the card stays readable and searchable.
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
							ui.text { function() return (current() or {}).plan or "" end, text_size = "$font.size.sm", color = "$text.secondary" },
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
				if not item.details then return nil end
				return ui.row { gap = "$space.2", items = "center",
					ui.text { function() return (account(item.value) or {}).plan or "" end, text_size = "$font.size.sm", color = "$text.secondary" },
					ui.show(function()
						local a = account(item.value)
						return a and a.can_switch and not a.pinned
					end, function()
						return ui.div { px = "$space.2", py = "$zeron.space.hair", rounded = "$radius.md", bg = "$zeron.menu.selected",
							ui.text { function() return if (account(item.value) or {}).active then "Pin" else "Use account" end,
								text_size = "$font.size.sm", color = "$text.primary" } }
					end),
				}
			end,
			on_open = function() c.cmd("models") end,
			on_choose = function(value)
				for _, choice in ipairs(choices()) do
					if choice.value ~= value or choice.disabled then continue end
					if value == "reset" then c.cmd("cancel_model")
					elseif value == "auto" then c.cmd("route")
					else
						local a = account(value)
						if a and a.route then c.cmd("route", Accounts.request(c.j(), a.route)) end
					end
					return
				end
			end,
		}
	end)
end
