local ds = require("@ds")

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

local function control(label, fn, tone)
	return ds.Button { label, label = label, id = "astra-rig-" .. string.lower(label), size = "sm", tone = tone or "ghost", on_click = fn }
end

local Confirmation = ui.component(function(props)
	local prompt = props.prompt
	local answer = ui.use_state("")
	local function cancel()
		props.fire("rig", { action = "cancel", id = prompt.id })
	end
	local function confirm()
		props.fire("rig", { action = "confirm", id = prompt.id, value = answer:peek() })
	end
	return ui.column {
		w_full = true, p = 12, gap = 8,
		bg = "$zeron.secondary.bg", rounded = "$radius.md",
		ds.Text { prompt.title, style = "heading", wrap = true },
		ds.Text { prompt.effect, tone = "secondary", wrap = true },
		ds.TextArea {
			value = answer, label = prompt.input, rows = 2, max_rows = 5, w_full = true,
			autofocus = true, dictation = false,
			on_key = function(e)
				if e.key == "Escape" then
					cancel()
					return true
				end
				return false
			end,
		},
		ui.row {
			w_full = true, justify = "end", gap = 6,
			control("Cancel", cancel),
			ds.Button {
				"Confirm", id = "astra-rig-confirm", label = "Confirm", tone = "primary", size = "sm",
				disabled = function()
					return prompt.required and not string.find(answer:get(), "%S")
				end,
				on_click = confirm,
			},
		},
	}
end)

local Panel = ui.component(function(props)
	local state, fire, panel = props.state, props.fire, props.panel
	local function view()
		return state:get().rig or {}
	end
	local selected = ui.use_state("Fleet")
	local filter = ui.use_state("")
	local function show(name)
		filter:set("")
		fire("rig", { action = "show", value = name })
	end
	local function close()
		show("")
		panel:set("")
	end
	ui.effect(function()
		local section = view().section
		if section and section ~= "" then
			selected:set(section)
		end
	end)

	local rows = ui.computed(function()
		local needle = string.lower(filter:get())
		local items = {}
		for i, row in ipairs(view().rows or {}) do
			local label = row.label or ""
			local haystack = label .. " " .. (row.status or "") .. " " .. (row.detail or "")
			if needle == "" or string.find(string.lower(haystack), needle, 1, true) then
				local first = (row.actions or {})[1]
				local key = if first then first.id else tostring(i) .. "/" .. label
				table.insert(items, { key = key, row = row })
			end
		end
		return items
	end)

	local function render(item, _, now)
		local function current()
			return now:get().row
		end
		local function detail()
			return current().detail or ""
		end
		local function status()
			return current().status or ""
		end
		local actions = ui.computed(function()
			return current().actions or {}
		end)
		local function button(action)
			return ds.Button {
				size = "sm", tone = "secondary", label = action.label, id = "astra-rig-action-" .. action.id,
				disabled = function() return view().busy or type(view().prompt) == "table" end,
				on_click = function() fire("rig", { action = "click", id = action.id }) end,
				ds.Text { action.label, style = "caption", truncate = true },
			}
		end
		return ui.column {
			w_full = true, gap = 4, py = 7, pl = (item.row.depth or 0) * 12,
			ui.row {
				w_full = true, gap = 8, items = "center",
				ds.Text {
					function() return current().label end,
					style = "body", weight = "$font.weight.medium", grow = 1, min_w = 0, wrap = true,
				},
				ui.show(function() return status() ~= "" end,
					ds.Text { status, style = "caption", tone = "accent", max_w = 164, wrap = true }),
			},
			ui.show(function() return detail() ~= "" end,
				ds.Text { detail, style = "caption", tone = "secondary", wrap = true, w_full = true }),
			ui.show(function() return #actions:get() > 0 end,
				ui.row {
					gap = 5, flex_wrap = true, w_full = true,
					ui.each(actions, button, { key = function(a) return a.id end }),
				}),
		}
	end

	local prompts = ui.computed(function()
		local p = view().prompt
		return if type(p) == "table" and p.id then { p } else {}
	end)

	return ui.column {
		w_full = true, grow = 1, min_h = 0, p = 12, gap = 8,
		ui.row {
			items = "center", w_full = true, gap = 5,
			ds.Text { "OpenRig", style = "heading", grow = 1 },
			control("Fleet", function() show("Fleet") end),
			control("Inbox", function() show("Inbox") end),
			control("Close", close),
		},
		ui.row {
			gap = 6, w_full = true, items = "center",
			ds.Select {
				name = "OpenRig section", value = selected, options = sections,
				w = 152, size = "sm", on_change = show,
			},
			ds.SearchField { value = filter, placeholder = "Filter", size = "sm", grow = 1 },
			control("Refresh", function() show(selected:peek()) end),
		},
		ui.show(function() return view().busy == true end,
			ds.Text { "Checking Core…", style = "caption", tone = "secondary" }),
		ui.show(function() return (view().notice or "") ~= "" end,
			ds.Text {
				function() return view().notice or "" end,
				style = "caption", wrap = true, tone = "secondary",
			}),
		ui.each(prompts, function(p) return Confirmation { prompt = p, fire = fire } end, {
			key = function(p) return p.id end, w_full = true,
		}),
		ui.scroll {
			id = "astra-rig-scroll", grow = 1, min_h = 0, w_full = true,
			ui.column {
				w_full = true, pr = 6, gap = 2,
				ui.each(rows, render, { key = function(item) return item.key end, w_full = true }),
			},
		},
	}
end)

return function(state, fire, panel)
	return Panel { state = state, fire = fire, panel = panel }
end
