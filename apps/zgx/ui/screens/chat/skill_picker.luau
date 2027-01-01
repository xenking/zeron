-- One keyboard-accessible, anchored list for the composer and slash commands.
local ds = require("@ds")
local Dropdown = require("@ds/dropdown")
local Skills = require("@app/screens/chat/skills")
local Actions = require("@app/screens/chat/skill_actions")

return function(c, view, page, close, place, navigation)
	local mode = page == "Modes"
	local token = Skills.owner(c.state:get())
	local value, expanded = ui.use_state(nil), ui.use_state("")
	local function locked()
		return not view.active() or Skills.owner(c.state:get()) ~= token or c.state:get().draft.uncertain
	end
	local function context() return Skills.context(view.j()) end
	local function muted() return (context().advice or {}).muted and Skills.session(view.j()) end
	local catalog = ui.computed(function()
		local list, byName = {}, {}
		for _, row in ipairs(Skills.catalog(c, "")) do
			local isMode = row.mode == true or row.phase ~= nil or (not row.available and row.group ~= "Skills" and not row.draftPin)
			if mode ~= isMode and not (row.suggestion and not mode) then continue end
			byName[row.name] = row
			table.insert(list, { value = row.name, label = row.name, icon = row.icon,
				keywords = row.keywords, badge = row.origin, badge_tip = row.tip, details = true,
				description = if row.status ~= "" then row.status elseif row.summary ~= "" then row.summary else nil })
		end
		return { list = list, byName = byName }
	end)
	local function current(name)
		return catalog:get().byName[name]
	end
	local function choose(name, pin)
		value:set(nil)
		local row = current(name)
		if locked() or not row then return end
		if row.change then c.cmd("cancel_pin", {name = name}) return end
		if row.selected and (row.draftPin == true) == pin then Skills.clear(c, row) return end
		if not pin and row.suggestion then
			Skills.respond(c, token, row.suggestion.id, "accept")
		elseif row.available or (pin and row.pinned) then
			Skills.select(c, name, pin)
		else return end
		if not pin then close() end
	end
	local function trailing(item)
		local name = item.value
		local function row() return current(name) or {} end
		local function pinned() return row().pinned or row().draftPin or false end
		local function pin_label() return (if pinned() then "Unpin " else "Pin ") .. name end
		local function details() return expanded:get() == name end
		return ui.row { items = "center", gap = "$space.1", shrink = 0,
			if item.badge then ds.Badge { item.badge, max_w = 82, tooltip = item.badge_tip } else nil,
			ui.show(function() return row().path ~= nil or row().phase ~= nil or (row().description or "") ~= "" end, function()
				return ds.IconButton { id = "skill-title-" .. name, size = "sm", icon = "info-circle",
					label = "Details for " .. name, lit = details,
					on_click = function() expanded:set(if details() then "" else name) end }
			end),
			ui.show(function() return row().selected end, function()
				return ds.IconButton { id = "skill-clear-" .. name, size = "sm", icon = "close", disabled = locked,
					label = function() return if row().draftPin then "Unpin from draft" else "Clear skill" end,
					on_click = function() if not locked() then Skills.clear(c, row()) end end }
			end),
			ui.show(function() return row().change ~= nil end, function()
				return ds.IconButton { id = "skill-cancel-" .. name, icon = "close", size = "sm", label = "Cancel change",
					disabled = locked, on_click = function() if row().change then choose(name, true) end end }
			end, function()
				return ui.show(function()
					return view.has("runtime_commands") and not row().draftPin and (row().available or row().pinned)
				end, function()
					return ds.IconButton { id = "skill-pin-" .. name, size = "sm", icon = "pin", lit = pinned,
						disabled = locked, label = pin_label, tooltip = pin_label, on_click = function() choose(name, true) end }
				end)
			end),
		}
	end
	local function wrap(item, button)
		local name = item.value
		local function row() return current(name) or {} end
		local function text(get, id)
			return ds.Text { get, id = id, style = "caption", tone = "secondary", wrap = true,
				w_full = true, selectable = true }
		end
		return ui.column { w_full = true, id = "skill-row-" .. name, button,
			ui.show(function() return expanded:get() == name end, function()
				return ui.column { id = "skill-details-" .. name, w_full = true, pl = 30, pr = 10, pb = 6, gap = 3,
					text(function() return row().description or "" end),
					ui.show(function() return row().phase ~= nil end, function()
						return text(function() return row().phase or "" end)
					end),
					text(function() return (row().tip or ""):gsub("\n", " · ") end, "skill-location-" .. name),
				}
			end),
			ui.presence(function() return (row().suggestion or {}).id end, function(id)
				return ui.column { w_full = true, pl = 30, pr = 8, pb = 6,
					text(function() return row().reason or "" end),
					ui.row { w_full = true, items = "center", justify = "between",
						ds.Text { "Suggested", style = "label", tone = "accent" },
						Actions("skill", name, function(action) Skills.respond(c, token, id, action) end, locked),
					} }
			end),
		}
	end
	return Dropdown {
		embedded = true, keep_open = true, placement = place, label = page, value = value,
		resize = { id = "skills-resize", label = "Resize " .. page },
		search = if mode then "Find a mode" else "Find a skill",
		search_id = "skills-search", list_id = "skills-list", keep_search_position = true, search_leading = navigation.back,
		search_trailing = ds.IconButton { id = "skills-refresh", icon = "refresh", label = "Refresh skills", size = "sm",
			disabled = function() return locked() or not (Skills.session(view.j()) or view.has("draft_skills")) end,
			on_click = function() if not locked() then Skills.refresh(c) end end },
		on_escape = navigation.escape, tab_target = navigation.previous, search_ref = navigation.search,
		items = function() return catalog:get().list end,
		empty = function(q) return { title = if q == "" then "No " .. string.lower(page) .. " available"
			else "No matching " .. string.lower(page) } end,
		description_item = function(item)
			return ds.Text { function()
				local row = current(item.value) or {}
				return if row.status and row.status ~= "" then row.status else row.summary or ""
			end, id = "skill-summary-" .. item.value, style = "caption", tone = "secondary", truncate = true, w_full = true }
		end,
		wrap_item = wrap, trailing_item = trailing,
		on_choose = function(name) choose(name, mode) end,
		on_alt_choose = function(name) choose(name, not mode) end,
		frame = function(list)
			return ui.column { id = "skill-picker-page", w_full = true, list,
				ui.show(muted, function()
					return ds.Button { "Resume skill suggestions", size = "sm", w_full = true, tone = "ghost",
						on_click = function() Skills.respond(c, token, nil, "unmute") end }
				end),
				ui.show(function() return (context().notice or "") ~= "" end, function()
					return ds.Text { function() return context().notice or "" end, style = "caption",
						tone = "secondary", wrap = true, w_full = true, p = 8 }
				end),
			}
		end,
	}
end
