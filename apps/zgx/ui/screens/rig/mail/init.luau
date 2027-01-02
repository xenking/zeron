-- One Studio mailbox. The list and the reader share the same native
-- selection. Only a deliberate action can change a message or contact a seat.
local ds = require("@ds")
local C = require("@app/screens/rig/mail/common")
local Thread = require("@app/screens/rig/mail/thread")

local layers = {
	{ value = "current", label = "Needs you", icon = "inbox" },
	{ value = "fyi", label = "FYI", icon = "info-circle" },
	{ value = "later", label = "Saved", icon = "clock-circle" },
	{ value = "decided", label = "History", icon = "check-circle" },
	{ value = "withdrawn", label = "Declined", icon = "close" },
	{ value = "replies", label = "Your replies", icon = "chat-round-line" },
	{ value = "sent", label = "Sent to agents", icon = "arrow-up-right" },
	{ value = "messages", label = "Agent messages", icon = "global" },
}
local pages = { Inbox = "current", Replies = "replies", Sent = "sent", Messages = "messages" }
local kinds = { decision = "Decide", todo = "To do", permission = "Permission", update = "FYI" }
local reset = ui.shared("astra.mail.reset", 0)
local beforeFile
-- A reply can finish just after leaving Inbox. Its original field stays
-- local until a receipt arrives for that exact snapshot.
local pending
local function page(layer)
	for section, name in pairs(pages) do
		if name == layer then return section end
	end
	return "Inbox"
end
local function title(layer)
	for _, item in ipairs(layers) do
		if item.value == layer then return item.label end
	end
	return "Inbox"
end
local function identity(item) return C.nonempty(item.draft, item.id) end

local function row(item, index, selected, open, network)
	local name = C.nonempty(item.author, "OpenRig")
	local preview = string.gsub(C.nonempty(item.text), "%s+", " ")
	local category = if item.kind == "closed" then "Closed"
		elseif (item.questions or {})[1] and item.questions[1].done then "To do" else kinds[item.kind]
	local detail = C.join(category or C.status(item.status), item.machine)
	return ui.button {
		id = "rig-mail-row-" .. index, label = name .. " · " .. item.title,
		w_full = true, min_w = 0, shrink = 0, rounded = "$radius.lg", cursor = "pointer",
		p = "$space.3", hover = { bg = "$hover" }, active = { bg = "$pressed" },
		bg = function() return if selected() then "$zeron.selected.flat.bg" else "#00000000" end,
		on_click = open,
		ui.column { w_full = true, min_w = 0, gap = "$space.1",
			ui.row { w_full = true, items = "center", gap = "$space.2",
				C.badge(name, network),
				ds.Text { name, weight = "$font.weight.semibold", style = "caption", grow = 1, min_w = 0, truncate = true },
				C.stamp(item.at),
			},
			if item.title ~= "" and item.title ~= name then ds.Text {
				item.title, w_full = true, truncate = true, weight = "$font.weight.medium",
			} else nil,
			if preview ~= "" and preview ~= item.title then ds.Text {
				preview, w_full = true, truncate = true, style = "caption", tone = "secondary",
			} else nil,
			if detail ~= "" then ui.row { w_full = true, items = "center", gap = "$space.2", pt = "$space.1",
				ds.Text { detail, style = "label", tone = "tertiary", grow = 1, min_w = 0, truncate = true },
				if item.answer then ui.div { w = 6, h = 6, rounded = "$radius.full", bg = "$accent" } else nil,
			} else nil,
		},
	}
end

return ui.component(function(p)
	local function view() return p.state:get().rig_mail or {} end
	local function busy() return view().busy == true end
	local width = ui.use_state(920)
	local function wide() return width:get() >= 685 end
	local layer = ui.use_state(pages[p.section()] or "current")
	local query, source = ui.use_state(""), ui.use_state("")
	local expanded, reading = ui.use_state(false), ui.use_state(false)
	local selection = ui.shared("astra.mail.selection", {})
	local target = ui.use_state(nil)
	local function remember(item)
		local nextSelection = table.clone(selection:peek())
		nextSelection[layer:peek()] = identity(item)
		selection:set(nextSelection)
	end
	local received
	local function load(name, ref)
		layer:set(name)
		received = view().selected
		target:set(ref)
		p.fire("rig_mail", { action = "load", layer = name, ref = ref })
	end
	local function choose(name)
		if busy() then return end
		query:set("")
		source:set("")
		expanded:set(false)
		reading:set(false)
		local section = page(name)
		if p.section() ~= section and pages[section] == name then
			p.go(section)
		else
			load(name)
		end
	end

	-- A Press deep link can select a row only by its verified Studio ID.
	-- Never answer the first unrelated item after a stale deep link.
	local activePage, previousRef, previousReset
	ui.effect(function()
		local section = p.section()
		local ref = if p.ref then p.ref() else nil
		if type(ref) ~= "string" or ref == "" then ref = nil end
		local epoch = reset:get()
		if not p.state:get().rig_mail or not pages[section] or busy()
			or (section == activePage and ref == previousRef and epoch == previousReset) then return end
		local prior = if not activePage and p.returning() then beforeFile else nil
		beforeFile = nil
		activePage, previousRef, previousReset = section, ref, epoch
		if prior and prior.section == section and prior.layer == view().layer then
			for _, item in ipairs(view().items or {}) do
				if item.id == prior.id then
					layer:set(prior.layer)
					remember(item)
					query:set(prior.query)
					source:set(prior.source)
					expanded:set(prior.expanded)
					reading:set(true)
					received = view().selected
					return
				end
			end
		end
		query:set("")
		source:set("")
		expanded:set(false)
		reading:set(false)
		load(pages[section], ref)
	end)
	ui.effect(function()
		local v = view()
		if v.busy or not (target:get() or v.receipt) or not v.selected or received == v.selected then return end
		for _, item in ipairs(v.items or {}) do
			if item.id == v.selected then
				received = item.id
				layer:set(v.layer)
				remember(item)
				target:set(nil)
				reading:set(true)
				return
			end
		end
	end)

	local function items()
		local v = view()
		if v.layer ~= layer:get() then return {} end
		return v.items or {}
	end
	local function sources()
		local options = { { value = "", label = "All sources", icon = "global" } }
		local seen = {}
		for _, item in ipairs(items()) do
			if item.machine and item.machine ~= "" and not seen[item.machine] then
				seen[item.machine] = true
				table.insert(options, { value = item.machine, label = item.machine, icon = "monitor" })
			end
		end
		return options
	end
	local filtered = ui.computed(function()
		local q = string.lower(query:get())
		local result = {}
		for i, item in ipairs(items()) do
			if source:get() == "" or source:get() == item.machine then
				if q == "" or string.find(string.lower(C.join(item.author, item.title, item.text,
					item.machine, item.ref, item.status, item.detail)), q, 1, true) then
					table.insert(result, { item = item, index = i })
				end
			end
		end
		return result
	end)
	local chosen = ui.computed(function()
		if target:get() then return {} end
		local key = selection:get()[layer:get()]
		for _, r in ipairs(filtered:get()) do
			if identity(r.item) == key then return { r.item } end
		end
		local first = filtered:get()[1]
		if first and wide() and (not reading:get() or query:get() ~= "") then return { first.item } end
		return {}
	end)
	local function selected() return chosen:get()[1] end
	local function showList()
		return not selected() or (wide() and not expanded:get()) or (not wide() and not reading:get())
	end
	local function showDetail()
		return selected() ~= nil and (wide() or reading:get())
	end

	local function open(item)
		if busy() then return end
		remember(item)
		target:set(nil)
		reading:set(true)
		if item.messages and not item.loaded and layer:peek() == "messages" then
			p.fire("rig_mail", { action = "messages", id = item.id })
		end
	end

	ui.effect(function()
		local v = view()
		if not pending or v.busy or not v.ready then return end
		local receipt = v.receipt
		if receipt and receipt.id == pending.id and receipt.action == pending.action then
			if pending.field and pending.field:peek() == pending.text then pending.field:set("") end
			if not v.selected and (pending.action == "layer" or pending.action == "answer") then
				expanded:set(false)
				reading:set(false)
			end
		end
		pending = nil
	end)
	local function detail(item, _, current)
		local function disabled()
			local active = selected()
			return busy() or not active or active.id ~= item.id or not showDetail()
		end
		local context = { item = item, current = current, p = p, disabled = disabled, layer = layer:peek() }
		context.openFile = function(ref)
			if disabled() then return end
			beforeFile = { section = p.section(), layer = layer:peek(), id = item.id,
				query = query:peek(), source = source:peek(), expanded = expanded:peek() }
			p.go("Files", ref)
		end
		context.send = function(arg, field)
			if disabled() then return end
			arg.id = item.id
			pending = { action = arg.action, id = item.id, field = field, text = arg.text }
			p.fire("rig_mail", arg)
		end
		return Thread(context)
	end

	local function header()
		return ui.row {
			w_full = true, items = "center", gap = "$space.1",
			ds.Dropdown {
				value = layer, label = "Inbox view", search = false, width = 212, items = layers,
				placement = { side = "bottom", align = "start", offset = 6 },
				trigger = function(menu)
					return ds.Button {
						id = "rig-mail-view", label = "Inbox view", size = "sm", tone = "ghost",
						disabled = busy, on_click = menu.toggle, gap = "$space.1",
						ds.Text { function() return title(layer:get()) end, weight = "$font.weight.semibold", max_w = 130, truncate = true },
						ui.div { rounded = "$radius.sm", px = "$space.1", bg = "$zeron.secondary.bg",
							ds.Text { function() return tostring(#items()) end, tone = "accent", style = "caption", tabular = true },
						},
						ds.Icon { name = "alt-arrow-down", size = 12 },
					}
				end,
				on_choose = choose,
			},
			ui.div { grow = 1, min_w = 0 },
			ds.Dropdown {
				value = source, items = sources, label = "Filter by source", width = 212, search = false,
				trigger = function(menu)
					return ds.IconButton { id = "rig-mail-sources", icon = "tuning", size = "sm", tone = "quiet",
						label = "Filter by source", tooltip = "Filter by source", on_click = menu.toggle,
						lit = function() return source:get() ~= "" end }
				end,
				on_choose = function() reading:set(false) end,
			},
			C.icon("refresh", "refresh", "Refresh", function() load(layer:peek(), target:peek()) end, busy),
		}
	end
	local function notice()
		local note = view().notice or ""
		-- A successful step already updates its check and progress count.
		return if note == "Step saved." or p.state:get().notice == note then "" else note
	end
	local function empty()
		if busy() then return "Loading…" end
		if #items() == 0 and notice() ~= "" then return notice() end
		if query:get() ~= "" or source:get() ~= "" then return "No matches" end
		if #items() > 0 then return "Choose a message" end
		if layer:get() == "current" then return "Nothing needs you" end
		return "No messages"
	end
	local function placeholder()
		return ui.column { grow = 1, basis = 0, min_w = 0, items = "center", justify = "center", p = "$space.5",
			ui.column { w_full = true, max_w = 340, items = "center", gap = "$space.3",
				ds.Icon { name = "inbox", size = 24, color = "$text.tertiary" },
				ds.Text { empty, tone = "secondary", wrap = true, max_w = 318 },
				ui.show(function() return not busy() and #items() == 0 and notice() ~= "" end, function()
					return ui.row { items = "center", justify = "center", flex_wrap = true, gap = "$space.2",
						C.button("reload", "Refresh", function() load(layer:peek(), target:peek()) end, busy, "secondary", "refresh"),
						C.button("requests", "Core requests", function() p.go("Requests") end),
					}
				end),
			},
		}
	end
	local function folder(id, label, name)
		return ds.Button {
			id = "rig-mail-" .. id, label = label, tone = "ghost", size = "sm", disabled = busy,
			on_click = function() choose(name) end,
			ui.text { label, color = function() return if layer:get() == name then "$accent" else "$text.secondary" end },
		}
	end
	local function list()
		return ui.column {
			id = "rig-mail-list", w = function()
				return if wide() then (if width:get() >= 870 then 308 else 272) else width:get()
			end, h_full = true, min_h = 0, min_w = 0, shrink = 0,
			ui.column { w_full = true, gap = "$space.2", px = "$space.3", py = "$space.3",
				header(),
				ui.show(function() return layer:get()=="sent" end, function()
					return ui.row { w_full=true, justify="end",
						C.button("new-request", "Ask agent", function() choose("messages") end, busy, "secondary", "pen-new-square") }
				end),
				ds.TextField {
					input_id = "rig-mail-search", value = query, icon = "search", placeholder = function()
                        if layer:get()=="sent" then return "Search sent requests" end
                        if layer:get()=="messages" then return "Search agents" end
                        return "Search inbox"
                    end,
					size = "sm", name = "Search inbox", w_full = true, clearable = true, escape_clears = true, inputmode = "search",
				},
				ui.show(function() return layer:get() == "replies" or view().bounded end, function()
					return C.muted(function() return if layer:get() == "replies" then "Last 14 days" else "Partial results" end)
				end),
			},
			ui.scroll { w_full = true, grow = 1, min_h = 0, basis = 0,
				ui.column { w_full = true, px = "$space.2",
					ui.show(function() return #filtered:get() == 0 and not wide() end, placeholder),
					ui.each(filtered, function(r)
						local function active() return selected() and selected().id == r.item.id or false end
						return row(r.item, r.index, active, function() open(r.item) end,
							layer:peek() == "messages" or layer:peek() == "sent")
					end, { key = function(r) return r.item.id end, w_full = true }),
				},
			},
			C.line(),
			ui.row { w_full = true, justify = "between", items = "center", flex_wrap = true,
				px = "$space.2", py = "$space.2",
				folder("replies", "Your replies", "replies"),
				folder("saved", "Saved", "later"),
				folder("history", "History", "decided"),
			},
		}
	end
	local function reader()
		return ui.column {
			id = "rig-mail-detail", grow = 1, basis = 0, min_w = 0, h_full = true, min_h = 0,
			ui.row { w_full = true, gap = "$space.1", items = "center", px = "$space.3", pt = "$space.2",
				ui.show(function() return not wide() end, function()
					return C.button("back", "List", function() reading:set(false) end, nil, "ghost", "arrow-left")
				end),
				ui.div { grow = 1, min_w = 0 },
				ui.show(function() return selected() and selected().later == true end, function()
					return C.button("later", "Later", function()
						local item = selected()
						if not item or not item.later or busy() then return end
						pending = { id = item.id, action = "layer" }
						p.fire("rig_mail", { action = "layer", id = item.id, layer = "later" })
					end, busy, "ghost", "clock-circle")
				end),
				ui.show(wide, function()
					return C.icon("expand", function() return if expanded:get() then "collapse-arrows" else "expand-arrows" end,
						function() return if expanded:get() then "Show inbox" else "Expand thread" end,
						function() expanded:set(not expanded:peek()) end)
				end),
			},
			ui.each(chosen, detail, { key = function(item) return item.id end, grow = 1, min_h = 0, basis = 0, w_full = true }),
		}
	end
	return ui.column {
		id = "rig-mail", grow = 1, min_h = 0, min_w = 0, w_full = true,
		on_resize = function(size) if size.w > 0 and width:peek() ~= size.w then width:set(size.w) end end,
		ui.show(function() return #items() > 0 and notice() ~= "" end, function()
			return ui.row { w_full = true, px = "$space.3", py = "$space.2",
				C.muted(notice),
			}
		end),
		ui.row { w_full = true, grow = 1, basis = 0, min_h = 0, min_w = 0, items = "stretch",
			ui.show(showList, list),
			ui.show(function() return showList() and wide() end, function()
				return ui.div { w = 1, h_full = true, bg = "$border", shrink = 0 }
			end),
			ui.show(showDetail, reader),
			ui.show(function() return wide() and not selected() end, placeholder),
		},
	}
end)
