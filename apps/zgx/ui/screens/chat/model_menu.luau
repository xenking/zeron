-- Compose the account column around Zeron's native model list. The list
-- retains keyboard search, favorites, scrolling, placement and focus.
local ds = require("@ds")
local Accounts = require("@app/screens/chat/accounts")
local Routes = require("@app/screens/chat/routes")
local M = {}

local inks = {
	none = "$text.tertiary", minimal = "$text.secondary", low = "#79a6ee",
	medium = "$success", high = "$warning", xhigh = "#e47b49", max = "$danger",
	persistent = "$accent", swarm = "$accent", ["swarm-deep"] = "$accent",
}

local function level(value)
	if value == "extra_high" or value == "extra-high" then return "xhigh" end
	if value == "off" then return "none" end
	return value or "default"
end

function M.icon(value)
	local key = level(value)
	return if inks[key] then "effort-" .. key else "lightbulb-minimalistic"
end

function M.ink(value)
	return inks[level(value)] or "$text.secondary"
end

function M.name(value)
	if level(value) == "xhigh" then return "Extra high" end
	return string.upper(string.sub(value, 1, 1)) .. string.sub(value, 2)
end

local function rule()
	return ui.div { w_full = true, h = 1, bg = "$border.subtle", shrink = 0 }
end

function M.bolt(mode)
	return if mode == "ultrafast" then "fast-tier-double" else "fast-tier"
end

function M.speedName(mode)
	return if mode == "ultrafast" then "Super Fast" elseif mode == "fast" then "Fast" else "Standard"
end

-- Each list is the server's offer for the selected route. A model switch
-- can revoke an item between pointer down and pointer up.
function M.choose(c, kind, value)
	if not c.active() then return end
	local j = c.j()
	if Routes.blocked(j) then return end
	if kind == "effort" and value ~= j.effort and table.find(Routes.efforts(j), value) then
		c.cmd("effort", { effort = value })
	elseif kind == "speed" then
		Routes.choose_speed(c, value)
	end
end

local presets = { 60, 240, 720, 1440 }

local function time_name(minutes)
	return if minutes % 60 == 0 then tostring(minutes / 60) .. "h" else tostring(minutes) .. "m"
end

function M.effortHint(j)
	local label = "Reasoning effort · " .. M.name(j.effort or "default")
	if j.effort ~= "persistent" then return label end
	if j.running and j.persistent_turn then
		if j.persistent_turn.mode == "fell_back_to_max" then return label .. " · Running at Max" end
		local until_time = j.persistent_turn.deadline
		if until_time then return label .. " · Until " .. string.sub(until_time, 12, 16) .. " UTC" end
	end
	return if j.persistent_budget then label .. " · " .. time_name(j.persistent_budget.minutes) else label
end

function M.duration(c, prefix)
	local function budget()
		local j = c.j()
		local v = j.persistent_budget
		if v and v.supported and j.effort == "persistent" and not j.running
			and (not j.session_id or not j.pending_model) and not Routes.blocked(j)
			and table.find(Routes.efforts(j), "persistent") then return v end
		return nil
	end
	local function scope()
		local v = budget()
		if v then return (c.j().pending_model or c.j().model or "") .. "/" .. tostring(v.minutes) end
	end
	return ui.presence(scope, function()
		local v = budget()
		if not v then return ui.div {} end
		local text = ui.use_state(if table.find(presets, v.minutes) then "" else tostring(v.minutes))
		local function valid(minutes)
			local live = budget()
			return live and minutes and minutes >= live.min_minutes and minutes <= live.max_minutes
		end
		local function choose(minutes)
			if c.active() and valid(minutes) and minutes ~= budget().minutes then
				c.cmd("persistent_budget", { minutes = minutes })
			end
		end
		local function value()
			local s = text:get()
			return if string.match(s, "^%d+$") then tonumber(s) else nil
		end
		local buttons = {}
		for _, n in ipairs(presets) do
			if not valid(n) then continue end
			local selected = n == v.minutes
			table.insert(buttons, ds.Button {
				id = prefix .. "-time-" .. n, label = "Persistent · " .. time_name(n),
				size = "xs", px = "$space.2", tone = if selected then "secondary" else "ghost",
				role = "radio", checked = selected, on_click = function() choose(n) end,
				time_name(n),
			})
		end
		local function apply() choose(value()) end
		return ui.row { w_full = true, items = "center", gap = 2, flex_wrap = true,
			px = if prefix == "model" then "$space.2" else nil,
			py = if prefix == "model" then "$space.1" else nil,
			ds.Icon { name = "clock-circle", color = "$text.secondary", size = 14 },
			ui.row { items = "center", gap = 2, table.unpack(buttons) },
			ui.div { grow = 1 },
			ui.row { gap = 2, items = "center",
				ds.TextField { input_id = prefix .. "-minutes", value = text, name = "Persistent minutes", size = "sm",
					w = 61, placeholder = "min", inputmode = "numeric", select_on_focus = true,
					on_key = function(e)
						if e.key == "Enter" then apply() return true end
						return false
					end },
				ui.show(function() return text:get() ~= "" end, ds.Text { "min", tone = "secondary", style = "caption" }),
				ds.Button { id = prefix .. "-apply", size = "xs", icon = true, tone = "ghost", label = "Apply duration",
					tooltip = tostring(v.min_minutes) .. "–" .. tostring(v.max_minutes) .. " min",
					disabled = function() return not valid(value()) or value() == v.minutes end,
					on_click = apply, ds.Icon { name = "check", size = 14 } },
			},
		}
	end)
end

local function picker_width()
	local size = ui.window and ui.window.size and ui.window.size:get()
	local width = (size and size.width) or 760
	-- Spend the outer margins before clipping the active model's label.
	return math.min(width - 56, math.clamp(math.floor(width * 0.88), 660, 720))
end

local function source_width()
	-- Leave the model column room for the full effort and speed ladders.
	return math.clamp(picker_width() - 484, 150, 184)
end

local function levels(c)
	local function efforts() return Routes.efforts(c.j()) end
	local function speeds() return Routes.speed_toggles(c.j()) end
	local function bg(selected)
		return function() return if selected() then "$zeron.menu.selected" else "#00000000" end
	end
	local function label_fits()
		local count = #efforts() + #speeds()
		-- Leave room for the model name, its logo, the star and the label
		-- before spending 24px plus a 2px gap per offered setting.
		return picker_width() - source_width() - count * 26 >= 298
	end
	return ui.show(function() return not Routes.blocked(c.j()) and (#efforts() > 0 or #speeds() > 0) end, function()
		return ui.row { id = "model-picker-controls", h = 24, shrink = 0, items = "center", gap = "$space.2",
			ui.each(ui.computed(efforts), function(value)
				local function selected() return (c.j().effort or "default") == value end
				local name = M.name(value)
				return ds.Button {
					label = "Effort · " .. name, tooltip = "Reasoning effort · " .. name,
					size = "xs", px = "$space.1", shrink = 0, tone = "ghost", gap = "$space.1",
					role = "radio", checked = selected, bg = bg(selected),
					on_click = function() M.choose(c, "effort", value) end,
					ds.Icon { name = M.icon(value), size = 16, color = M.ink(value) },
					ui.show(function() return selected() and label_fits() end,
						ui.text { name, color = "$text.primary" }),
				}
			end, { key = function(v) return v end, direction = "row", items = "center", gap = 2 }),
			ui.show(function() return #efforts() > 0 and #speeds() > 0 end,
				ui.div { w = 1, h = 14, bg = "$border" }),
			ui.show(function() return #speeds() > 0 end, function()
				return ui.each(ui.computed(speeds), function(mode)
					local function selected() return (c.j().speed or "standard") == mode end
					local name = M.speedName(mode)
					return ds.Button {
						id = "model-picker-" .. mode, label = "Speed · " .. name,
						tooltip = function()
							if selected() then return "Turn off " .. name end
							return if Routes.unverified(c.j(), mode)
								then name .. " · Paid, eligibility unverified" else "Turn on " .. name
						end,
						size = "xs", icon = true, shrink = 0, tone = "ghost", role = "checkbox", checked = selected, bg = bg(selected),
						on_click = function() M.choose(c, "speed", mode) end,
						ds.Icon { name = M.bolt(mode), size = 16,
							color = function() return if selected() then "$warning" else "$text.secondary" end },
					}
				end, { key = function(v) return v end, direction = "row", gap = 2, items = "center" })
			end),
		}
	end)
end

local function sources(current, starred, models, input, limit, height, open_routes)
	local search, focused, cursor = ui.use_state(""), ui.use_state(false), ui.use_state(nil)
	local refs = {}
	local catalog = require("@app/screens/chat/store").catalog
	local matching = ui.computed(function()
		local items = {}
		local needle = string.lower(search:get())
		for _, v in ipairs(catalog:get().harnesses) do
			local item = if v.id == "jcode" then {id = v.id, label = "All", glyph = "list"} else v
			local label = string.lower(item.label)
			local provider = string.lower(item.provider or "")
			if string.find(label .. " " .. provider, needle, 1, true)
				or string.find(provider .. " " .. label, needle, 1, true)
				or (provider == "anthropic" and string.find("claude " .. label, needle, 1, true)) then
				table.insert(items, item)
			end
			if v.id == "jcode" and string.find("favorites", needle, 1, true) then
				table.insert(items, { id = starred, label = "Favorites", glyph = "star" })
			end
		end
		return items
	end)
	local function highlight(id)
		cursor:set(id)
		local ref = id and refs[id]
		if ref and ref:peek() then ref:peek():scroll_into_view { block = "nearest" } end
	end
	local function position(list, id)
		for i, item in ipairs(list) do
			if item.id == id then return i end
		end
		return 1
	end
	ui.effect(function()
		search:get()
		local first = matching:peek()[1]
		highlight(first and first.id)
	end)
	local function choose(id)
		if id then current:set(id) end
		if models:peek() then models:peek():focus() end
	end
	local function keys(e)
		if e.key == "Tab" then
			if e.shift and open_routes() then return true end
			choose(nil)
			return true
		end
		local items = matching:peek()
		local i = position(items, cursor:peek())
		if e.key == "Enter" then
			choose(items[i] and items[i].id)
			return true
		elseif e.key == "ArrowDown" or e.key == "ArrowUp" then
			if #items > 0 then
				i = (i - 1 + (if e.key == "ArrowDown" then 1 else -1)) % #items + 1
				highlight(items[i].id)
			end
			return true
		end
		return false
	end
	return ui.column { w = source_width, p = "$space.1", gap = "$space.1", shrink = 0,
		ds.TextField { value = search, placeholder = "Sources", input_id = "model-sources", icon = "search",
			input_ref = input, on_key = keys, on_focus_change = function(inside)
				focused:set(inside)
				if inside then
					local items = matching:peek()
					local item = items[position(items, current:peek() or "jcode")]
					highlight(item and item.id)
				end
			end,
			clearable = true, escape_clears = true, w_full = true, size = "sm" },
		ui.scroll { w_full = true, max_h = function() return limit() end, fade = {8, 8}, fade_overflow = true,
			ui.each(matching, function(initial, _, item)
				local ref = ui.ref()
				refs[initial.id] = ref
				ui.on_cleanup(function() if refs[initial.id] == ref then refs[initial.id] = nil end end)
				local function here() return (current:get() or "jcode") == initial.id end
				local function name() return item:get().label end
				local function left() return item:get().left end
				return ds.Button {
					ref = ref, role = "tab", selected = here, label = name, size = "xs", w_full = true, tone = "ghost",
					justify = "start", gap = "$space.2", pr = "$space.2",
					pl = if initial.account then "$space.4" else "$space.2",
					tooltip = function()
						local v = item:get()
						return if v.account then v.provider .. " · " .. name() .. " · " .. Accounts.method(v.method) else name()
					end,
					bg = function()
						local lit = if focused:get() then cursor:get() == initial.id else here()
						return if lit then "$zeron.menu.selected" else "#00000000"
					end,
					on_click = function() choose(initial.id) end,
					if initial.mark then ds.Mark { name = initial.mark, bare = true, size = 15 }
						else ds.Icon { name = initial.glyph or "routing", size = 15 },
					ui.text { name, literal = true, truncate = true, grow = 1, min_w = 0, color = "$text.primary" },
					ui.text { function() return Accounts.percent(left()) end, color = function() return Accounts.tone(left()) end,
						text_size = "$font.size.sm", shrink = 0 },
				}
			end, { key = function(v) return v.id end, gap = "$zeron.list.gap", w_full = true, shrink = 0,
				on_resize = function(size) height:set(size.h) end }),
		},
	}
end

local function account_route(j, id, source)
	local route
	for _, r in ipairs(j.routes or {}) do
		if r.model == id and r.available and r.account and Accounts.source(j, r) == source then
			if route then return nil end
			route = r
		end
	end
	return route
end

-- A provider tab lets Jcode choose among that provider's accounts. A bare
-- model ID cannot disambiguate *different* providers offering the same ID.
local function provider_choice(j, id, source)
	if not source or string.sub(source, 1, 9) ~= "provider/" then return true end
	local pinned = j.pending_provider or (j.route_pin and j.route_pin.provider)
	if pinned then return Accounts.provider_source(pinned) == source end
	local found = false
	for _, r in ipairs(j.routes or {}) do
		if r.model == id and r.available then
			if Accounts.provider_source(r.provider) ~= source then return false end
			found = true
		end
	end
	return found
end

function M.browser(c)
	local source_height = ui.use_state(0)
	local routing = ui.use_state(false)
	local showHidden = ui.use_state(false)
	local preferences = ui.computed(function() return Routes.preferences(c.state:get(), showHidden:get()) end)
	local function preference(id, source)
		local group = preferences:get().groups[id]
		if not group then return nil end
		return group[if string.sub(source, 1, 1) == "*" then "jcode" else source]
	end
	local function selected(source)
		local j = c.j()
		if not source or string.sub(source, 1, 8) ~= "account/" then
			local id = j.pending_model or j.model
			if source and string.sub(source, 1, 9) == "provider/" and j.session_id and not j.pending_model and j.provider then
				return Accounts.provider_source(j.provider) == source
			end
			return provider_choice(j, id, source) and Routes.supports_pending(j, id)
		end
		local r = account_route(j, j.pending_model or j.model, source)
		if not r then return false end
		if j.pending_account then
			return j.pending_account == r.account and j.pending_provider == r.provider and j.pending_api_method == r.api_method
		end
		if j.route_pin then return Accounts.source(j, j.route_pin) == source end
		return Accounts.serving(j,r.account) and Accounts.provider(j, r.provider)
	end
	local function enabled(id, source)
		local j = c.j()
		if j.route_pin and j.route_pin.scope == "server" and j.model ~= id then return false end
		if string.sub(source, 1, 8) == "account/" then
			return Accounts.can_pick(j) and account_route(j, id, source) ~= nil
		end
		return (not j.route_pin or j.model == id) and provider_choice(j, id, source) and Routes.supports_pending(j,id)
	end
	return {
		controls = function() return levels(c) end,
		details = function() return M.duration(c, "model") end,
		resize = { id = "model-resize", label = "Resize model list", chrome = 100,
			enabled = function() return not routing:get() end,
			side_height = function() return source_height:get() end },
		width = picker_width,
		enabled = enabled,
		selected = selected,
		visible = function(id, source)
			return not preferences:get().groups[id] or preference(id, source) ~= nil
		end,
		starred = function(id, source)
			local p = preference(id, source)
			return p ~= nil and p.starred
		end,
		toggle_star = function(id, source)
			if c.active() then Routes.toggle(preference(id, source), "starred") end
		end,
		visibility_button = function(id, source)
			local function hidden()
				local p = preference(id, source())
				return p ~= nil and p.hidden
			end
			local function label() return if hidden() then "Unhide" else "Hide" end
			return ds.Button { icon = true, size = "xs", label = label, tooltip = label, tone = "ghost",
				on_click = function()
					if c.active() then Routes.toggle(preference(id, source()), "hidden") end
				end,
				ds.Icon { name = function() return if hidden() then "eye-closed" else "eye" end,
					color = "$text.tertiary", size = 15 } }
		end,
		pick = function(id, source)
			if not c.active() or not enabled(id, source) then return true end
			if string.sub(source, 1, 8) ~= "account/" then return false end
			local j = c.j()
			local r = account_route(j, id, source)
			if r then c.cmd("route", Accounts.request(j, r)) end
			return true
		end,
		frame = function(list, source, starred, close, models, input, limit)
			local panel = ui.ref()
			local height
			ui.on_cleanup(function() routing:set(false) showHidden:set(false) end)
			local function open_routes()
				if not c.can_route() or not c.active() then return false end
				height = panel.height or 294
				routing:set(true)
				c.cmd("models")
				return true
			end
			local function back()
				routing:set(false)
				ui.after(0, function() if c.active() and models:peek() then models:peek():focus() end end)
				return true
			end
			ui.effect(function()
				if routing:get() and not c.can_route() then back() end
			end)
			local function resettable()
				local j = c.j()
				return j.pending_model ~= nil or (not j.session_id and j.route_blocked ~= nil and j.route_blocked ~= false)
			end
			local function hidden_controls() return preferences:get().hasHidden end
			local function footer() return c.can_route() or resettable() or hidden_controls() end
			local contents = ui.column { id = "model-picker-page", ref = panel, w_full = true,
				ui.row { w_full = true, items = "stretch",
					sources(source, starred, models, input, limit, source_height, open_routes),
					ui.div { w = 1, bg = "$border.subtle", shrink = 0 },
					ui.column { grow = 1, min_w = 0, basis = 0, list },
				},
				ui.show(footer, function()
					return ui.column { w_full = true, rule(),
						ui.row { w_full = true, p = "$space.1", items = "center", gap = "$space.1",
							ui.show(hidden_controls, function()
								local function label() return if showHidden:get() then "Hide excluded" else "Show hidden" end
								return ds.Button { icon = true, size = "sm", tone = "ghost", label = label, tooltip = label,
									on_click = function() showHidden:toggle() end,
									ds.Icon { name = function() return if showHidden:get() then "eye" else "eye-closed" end, size = 15 } }
							end),
							ui.show(resettable, function()
								return ds.Button { function() return if c.j().session_id then "Cancel switch" else "Use server defaults" end,
									tone = "secondary", size = "sm", on_click = function()
										if c.active() and resettable() then c.cmd("cancel_model") end
									end }
							end),
							ui.show(c.can_route, ds.Button { id = "model-picker-account", label = "Routing & limits", tone = "ghost",
								grow = 1, min_w = 0, justify = "start", gap = "$space.2", size = "sm",
								on_click = open_routes,
								ds.Icon { name = "routing", size = 15 },
								ui.text { "Routing & limits", color = "$text.primary" },
								ui.div { grow = 1 },
								ui.text { function() return Accounts.state(c.j()) end, min_w = 0, max_w = 250, truncate = true },
								ds.Icon { name = "alt-arrow-right", size = 12 },
							}),
						},
					}
				end),
			}
			return ui.column { w_full = true,
				ui.show(function() return not routing:get() end, contents),
				ui.show(function() return routing:get() end, function()
					return c.route_page(back, close, height)
				end),
			}
		end,
	}
end

return M
