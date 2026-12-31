-- Use the same controls from the route chip and the footer of the model picker.
local ds = require("@ds")
local Dropdown = require("@ds/dropdown")
local Accounts = require("@app/screens/chat/accounts")
local Routes = require("@app/screens/chat/routes")

return function(c, chip)
	local rows = ui.computed(function()
		local j = c.j()
		if j.session_id and j.pending_model then return {} end
		return Routes.picker(j, j.pending_model or j.model)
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
		if (#accounts > 0 or j.route_pin or j.pending_account) and Accounts.exact(j) then
			local automatic = not j.pending_account and not j.route_pin and not (j.route_decision or {}).pending
			table.insert(list, { value = "auto", label = "Auto account", icon = if automatic then "check" else "routing",
				disabled = not Accounts.can_pick(j) })
		end
		for _, a in ipairs(accounts) do
			if Accounts.exact(j) and not a.offered and not a.active and not a.pinned then continue end
			table.insert(list, { value = "account/" .. a.key, label = a.name, mark = Routes.mark(a.provider, j.model),
				description = a.detail, tag = if not a.windows or #a.windows == 0 then a.plan else nil, disabled = not a.can_switch })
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
			label = "Routing & limits", value = ui.use_state(nil), items = choices, search = false,
			resize = { id = "routing-resize", label = "Resize routing list", chrome = 56 },
			width = 440, placement = c.place, open_with = c.open_routes,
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
			description_item = function(item)
				local a = account(item.value)
				if not a or a.reason or not a.windows or #a.windows == 0 then return nil end
				return Accounts.meters(function() return account(item.value) end)
			end,
			trailing_item = function(item)
				if not account(item.value) then return nil end
				return ui.div { w = 14, shrink = 0, ui.show(function()
					local row = account(item.value)
					return row and (row.pinned == true or row.active)
				end, ds.Icon { name = function()
					local row = account(item.value)
					return if row and row.pinned then "check" else "status-done"
				end, size = 14 }) }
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
