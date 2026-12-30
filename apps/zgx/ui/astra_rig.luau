local ds = require("@ds")
local tree = require("@ds/tree_line")

local sections = {
	{ value = "Fleet", label = "Fleet" },
	{ value = "Inbox", label = "Inbox" },
	{ value = "Needs", label = "Needs attention" },
	{ value = "Chat", label = "Agent chat" },
	{ value = "Work", label = "Work" },
	{ value = "Build", label = "Build" },
	{ value = "Scopes", label = "Scopes" },
	{ value = "Usage", label = "Usage" },
	{ value = "UsageHosts", label = "Usage by host" },
	{ value = "Cost", label = "Cost" },
	{ value = "Connections", label = "Connections" },
	{ value = "System", label = "System" },
	{ value = "Config", label = "Config" },
	{ value = "Terminals", label = "Terminal views" },
}

local decision = require("@app/screens/chat/rig_decision")

local function statusColor(status)
	local value = string.lower(status)
	if value == "ok" or value == "running" or value == "active" or value == "online" then
		return "$zeron.tone.success.ink"
	elseif value == "pending" or value == "waiting" or value == "blocked" or value == "parked" then
		return "$zeron.tone.warning.ink"
	elseif value == "unavailable" or value == "error" or value == "failed" or value == "offline" then
		return "$danger"
	end
	return "$text.tertiary"
end

-- Preserve the host path when a nested seat matches the filter.
local function visibleRows(rows, query, accept)
	local needle = string.lower(query)
	local include, parents = {}, {}
	for index, row in ipairs(rows) do
		local depth = row.depth or 0
		parents[depth] = index
		if accept(row) and (needle == "" or string.find(string.lower(row.label or ""), needle, 1, true)
			or string.find(string.lower(row.status or ""), needle, 1, true)
			or (row.inbox and string.find(string.lower(row.inbox.text), needle, 1, true))
			or string.find(string.lower(row.detail or ""), needle, 1, true)) then
			for level = 0, depth do
				if parents[level] then include[parents[level]] = true end
			end
		end
	end
	local result, nextAt = {}, {}
	for index, row in ipairs(rows) do
		if include[index] then
			local first = (row.actions or {})[1]
			local key = if row.inbox then row.inbox.key elseif first then first.id else `{index}/{row.depth}/{row.label}`
			if row.work and row.actions[2] then key ..= "/" .. row.actions[2].id end
			if row.decision then
				for _, a in ipairs(row.actions) do key ..= "/" .. a.id end
			end
			table.insert(result, { key = key, row = row, branch = {} })
		end
	end
	for i = #result, 1, -1 do
		local item = result[i]
		local depth = item.row.depth or 0
		for level = 1, depth do
			item.branch[level] = nextAt[level] ~= nil and nextAt[level] < (nextAt[level - 1] or math.huge)
		end
		nextAt[depth] = i
	end
	return result
end

local function branches(depth, now, step)
	return ui.canvas {
		absolute = true, left = 0, top = 0, bottom = 0, w = step * depth,
		pointer_events = "none",
		draw = function(c, _, h)
			local branch = now:get().branch
			for i = 1, depth - 1 do
				if branch[i] then c:fill(tree.trunk(step * (i - 1) + 5, h), "$zeron.tree") end
			end
			c:fill(tree.branch {
				x = step * (depth - 1) + 5, mid = 17, tip = depth * step - 4,
				h = h, bend = 5, on = branch[depth] == true,
			}, "$zeron.tree")
		end,
	}
end

local Panel = ui.component(function(props)
	local state, fire, panel = props.state, props.fire, props.panel
	local function view()
		local r = state:get().rig or {}
		-- When the inspector mounts, the last chat state can still own a
		-- text field. Wait for the panel's own read before mounting controls.
		return if r.decision_owner then {} else r
	end
	local selected = ui.use_state("Fleet")
	local filter = ui.use_state("")
	local expanded = ui.use_state("")
	local searching = ui.use_state(false)
	local tab = ui.use_state("Queue")
	local owner = ui.use_state("")
	local phase = ui.use_state("")
	local category = ui.use_state("")
	local function buildList()
		return view().section == "Build" and not view().inspecting
	end
	local allSeats = ui.use_state(false)
	local function workList()
		return view().section == "Work" and not view().inspecting
	end
	local function options(field, title)
		return function()
			local items, seen = { { value = "", label = title } }, {}
			for _, row in ipairs(view().rows or {}) do
				local value
				if field == "category" then
					value = row.category
				elseif row.work and row.work.tab == tab:get() then
					value = if field == "owner" then row.work.owner else row.status
				end
				if value and value ~= "" and not seen[value] then
					seen[value] = true
					table.insert(items, { value = value, label = value })
				end
			end
			return items
		end
	end
	local focused = ui.computed(function()
		if view().section == "Fleet" and not allSeats:get() then
			for _, row in ipairs(view().rows or {}) do
				if row.focused then return true end
			end
		end
		return false
	end)
	local function clearSearch()
		filter:set("")
		searching:set(false)
	end
	local function show(name)
		clearSearch()
		fire("rig", { action = "show", value = name })
	end
	local function close()
		panel:set("")
	end
	local restoredWork = nil
	ui.effect(function()
		local section = view().section
		if section and section ~= "" and section ~= selected:peek() then
			clearSearch()
			expanded:set("")
			selected:set(section)
			category:set("")
			allSeats:set(false)
			tab:set("Queue")
		end
		-- Restore the Work tab once per selected action. A background read
		-- must not undo a later manual tab change or clear a new filter.
		local target = nil
		if workList() then
			for _, row in ipairs(view().rows or {}) do
				if row.focused and row.work and row.actions[1] then
					target = row.actions[1].id
					if restoredWork ~= target then
						clearSearch()
						owner:set("")
						phase:set("")
						tab:set(row.work.tab)
					end
					break
				end
			end
		end
		restoredWork = target
	end)
	ui.effect(function()
		tab:get()
		owner:set("")
		phase:set("")
		clearSearch()
	end)
	local function confirming()
		local p = view().prompt
		return type(p) == "table" and p.id ~= nil and p.inline == nil
	end
	local function busy()
		return view().busy == true
	end
	local function editing()
		return view().prompt ~= nil
	end
	local rows = ui.computed(function()
		local function accept(row)
			if focused:get() then return row.focused end
			if buildList() and category:get() ~= "" then
				return row.category == category:get() or row.status == "Unavailable"
			end
			if not workList() then return true end
			if row.work then
				return row.work.tab == tab:get()
					and (owner:get() == "" or owner:get() == row.work.owner)
					and (phase:get() == "" or phase:get() == row.status)
			end
			-- A host appears through its matching children. Keep empty and failed reads visible.
			return (row.status == "Unavailable" and (row.depth == 0 or row.label == tab:get()))
				or (row.label == tab:get() and row.status == "0")
		end
		return visibleRows(view().rows or {}, if view().inspecting then "" else filter:get(), accept)
	end)

	ui.effect(function()
		local visible = rows:get()
		local key = expanded:peek()
		if key == "" then return end
		for _, item in ipairs(visible) do
			if item.key == key then return end
		end
		expanded:set("")
	end)

	local function render(item, _, now)
		if item.row.decision then
			return ui.column {
				w_full = true, py = "$space.1",
				decision.card(state, item.row, fire),
			}
		end
		local function current()
			return now:get().row
		end
		local function open()
			return expanded:get() == item.key
		end
		local function detail()
			local row = current()
			if row.inbox and not open() then return row.inbox.text end
			if row.work then
				local name = row.work.owner or "No single owner"
				local instance = row.work.instance
				if instance then
					local short = if #instance > 8 then "…" .. string.sub(instance, -8) else instance
					return name .. "  ·  " .. short
				end
				return name
			end
			return row.detail or ""
		end
		local function status()
			local row = current()
			if buildList() and row.depth == 1 and tonumber(row.status) and
				(category:get() ~= "" or filter:get() ~= "") then return "" end
			if workList() and row.depth == 1 and tonumber(row.status) and
				(owner:get() ~= "" or phase:get() ~= "" or filter:get() ~= "") then return "" end
			return row.status or ""
		end
		local depth = item.row.depth or 0
		local step = ui.theme.get("space.4") or 16
		local actions = ui.computed(function() return current().actions or {} end)
		if item.row.work or item.row.category then
			local action = item.row.actions[1]
			local extra = item.row.actions[2]
			local function active()
				return current().focused == true
			end
			local function background()
				return if active() then "$zeron.tone.accent.wash" else "#00000000"
			end
			return ui.row {
				w_full = true, min_w = 0, items = "center", gap = "$space.1",
				on_mount = function(el)
					if item.row.focused then ui.after(0, function() el:scroll_into_view { block = "nearest" } end) end
				end,
				ui.button {
					id = "astra-rig-action-" .. action.id, label = function() return current().label end,
					grow = 1, basis = 0, min_w = 0, items = "center", gap = "$space.2", cursor = "pointer",
					rounded = "$radius.md", bg = background, hover = { bg = "$zeron.field.hover" }, disabled = busy,
					relative = true, py = "$space.2", pr = "$space.1", pl = ui.raw(step * depth, "align with the tree branches"),
					on_click = function() fire("rig", { action = "click", id = action.id }) end,
					branches(depth, now, step),
					ui.column {
						grow = 1, basis = 0, min_w = 0, gap = "$space.1",
						ds.Text { function() return current().label end, weight = "$font.weight.medium", w_full = true, wrap = true },
						ds.Text { detail, tone = "secondary", style = "caption", w_full = true, truncate = true },
					},
					ui.text { status, literal = true, text_size = "$font.size.xs", max_w = 98, truncate = true,
						color = function() return statusColor(status()) end },
					ds.Icon { name = "alt-arrow-right", size = 14 },
				},
				if extra then ds.Button {
					extra.label, id = "astra-rig-action-" .. extra.id, label = extra.label, size = "sm", tone = "ghost",
					disabled = busy, on_click = function() fire("rig", { action = "click", id = extra.id }) end,
				} else nil,
			}
		end
		local function button(action)
			local function disabled()
				return busy() or editing()
			end
			local function click()
				fire("rig", { action = "click", id = action.id })
			end
			local id = "astra-rig-action-" .. action.id
			local icon = if action.label == "Trace" then "clock-circle"
				elseif string.find(action.label, "Open Jcode", 1, true) then "arrow-up-right" else "chat-round-line"
			local link = action.is_link
			if link and selected:peek() == "Inbox" then
				return ds.IconButton {
					id = id, icon = icon, size = "md", label = action.label,
					disabled = disabled, on_click = click,
				}
			end
			return ds.Button {
				size = "sm", tone = if link then "ghost" else "secondary",
				label = action.label, id = id,
				tooltip = if #action.label > 25 then action.label else nil,
				disabled = disabled, on_click = click,
				if link then ds.Icon { name = icon, size = 14 } else nil,
				ui.text { action.label, literal = true, max_w = 212, truncate = true },
			}
		end
		return ui.column {
			relative = true, w_full = true, gap = "$space.1", py = "$space.2", pl = ui.raw(step * depth, "align with the tree branches"),
			if depth > 0 then branches(depth, now, step) else nil,
			ui.row {
				w_full = true, gap = "$space.2", items = "center",
				ds.Text {
					function() return current().label end,
					style = "body", weight = "$font.weight.medium", grow = 1, min_w = 0, wrap = true,
				},
				ui.show(function() return status() ~= "" end, function()
					return ui.row {
						items = "center", gap = "$space.1", max_w = 124,
						ui.div { w = 5, h = 5, rounded = "$radius.full", shrink = 0, bg = function() return statusColor(status()) end },
						ds.Text { status, style = "caption", tone = "secondary", min_w = 0, wrap = true },
					}
				end),
				if item.row.inbox then ds.IconButton {
					id = "rig-details-" .. item.key, size = "sm", tone = "quiet", expanded = open,
					icon = function() return if open() then "alt-arrow-down" else "alt-arrow-right" end,
					label = function() return (if open() then "Hide details for " else "Show details for ") .. current().label end,
					on_click = function() expanded:set(if open() then "" else item.key) end,
				} else nil,
			},
			ui.show(function() return detail() ~= "" end, function()
				return ds.Text {
					detail, id = if item.row.inbox then "rig-text-" .. item.key else nil,
					style = "caption", tone = "secondary", wrap = true, w_full = true,
				}
			end),
			ui.show(function() return #actions:get() > 0 end, function()
				return ui.row {
					gap = "$space.1", flex_wrap = true, items = "center", justify = "end", w_full = true, pt = "$space.1",
					ui.each(actions, button, { key = function(a) return a.id end }),
				}
			end),
		}
	end

	local prompts = ui.computed(function()
		return if confirming() then { view().prompt } else {}
	end)

	return ui.column {
		w_full = true, grow = 1, min_h = 0, gap = "$space.2",
		ui.row {
			items = "center", w_full = true, gap = "$space.1",
			ds.Text { "OpenRig", style = "body", weight = "$font.weight.semibold", px = "$space.1" },
			ui.show(confirming, ds.Text { "Review", style = "body", tone = "secondary", grow = 1 }),
			ui.show(function() return not confirming() end, function()
				return ui.row {
					items = "center", gap = "$space.1", grow = 1,
					ds.Select {
						name = "OpenRig section", value = selected, options = sections,
						w = 152, size = "sm", on_change = show,
					},
					ui.div { grow = 1 },
					ds.IconButton {
						id = "astra-rig-filter", icon = "search", size = "sm", label = "Filter", lit = searching,
						disabled = function() return view().inspecting == true or editing() end,
						on_click = function()
							if searching:peek() then clearSearch() else searching:set(true) end
						end,
					},
					ds.IconButton {
						id = "astra-rig-refresh", icon = "refresh", size = "sm", label = "Refresh",
						disabled = function() return busy() or editing() end,
						on_click = function() fire("rig", { action = "show", value = selected:peek() }) end,
					},
				}
			end),
			ds.IconButton { id = "astra-rig-close", icon = "close", tone = "quiet", label = "Close", tooltip = "Close  ⌘.", on_click = close },
		},
		ui.show(buildList, function()
			return ds.Select {
				name = "Category", size = "sm", w_full = true, value = category,
				options = options("category", "All categories"),
			}
		end),
		ui.show(workList, function()
			return ui.column {
				w_full = true, gap = "$space.2",
				ds.Segmented {
					label = "Work", value = tab, fill = true,
					options = { { value = "Queue", label = "Queue" }, { value = "Workflows", label = "Workflows" } },
				},
				ui.row {
					w_full = true, gap = "$space.2",
					ui.div { grow = 1, min_w = 0, ds.Select {
						name = "Owner", size = "sm", w_full = true, value = owner, options = options("owner", "All owners"),
					} },
					ds.Select { name = "State", size = "sm", w = 126, value = phase, options = options("state", "All states") },
				},
				ui.row {
					w_full = true, justify = "end",
					ds.Button { "Sent to agents", id = "work-open-sent", size = "sm", tone = "ghost",
						on_click = function() require("@app/screens/rig").go("Sent") end },
				},
			}
		end),
		ui.show(focused, function()
			return ds.Button {
				"Show all seats", label = "Show all seats", size = "sm", tone = "ghost",
				on_click = function() allSeats:set(true) end,
			}
		end),
		ui.show(function() return searching:get() and not editing() and not view().inspecting end, function()
			return ds.SearchField {
				value = filter, placeholder = "Filter this section", name = "Filter this section",
				size = "sm", w_full = true, autofocus = true,
				on_key = function(e)
					if e.key == "Escape" then clearSearch() return true end
					return false
				end,
			}
		end),
		ds.Divider {},
		ui.show(function() return busy() and #rows:get() == 0 end, ds.Text { "Checking Core…", style = "caption", tone = "secondary" }),
		ui.show(function() return (view().notice or "") ~= "" end, ds.Text {
			function() return view().notice or "" end,
			style = "caption", wrap = true, w_full = true, tone = "secondary",
		}),
		ui.scroll {
			id = "astra-rig-scroll", grow = 1, min_h = 0, w_full = true,
			ui.column {
				w_full = true, pr = "$space.1",
				ui.each(prompts, function(p) return decision.Confirmation { prompt = p, fire = fire } end, {
					key = function(p) return p.id end, w_full = true,
				}),
				ui.show(function() return not confirming() end, function()
					return ui.column {
						w_full = true,
						ui.show(function() return not busy() and (filter:get() ~= "" or workList() or buildList()) and #rows:get() == 0 end,
							ds.Text { "No matches", tone = "secondary" }),
						ui.each(rows, render, { key = function(item) return item.key end, w_full = true }),
					}
				end),
			},
		},
	}
end)

return function(state, fire, panel)
	return Panel { state = state, fire = fire, panel = panel }
end
