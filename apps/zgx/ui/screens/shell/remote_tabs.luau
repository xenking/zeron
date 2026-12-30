-- Reuse the sidebar's virtual list. A row is a reference, never a session attach.
local ds = require("@ds")
local Spinner = require("@ds/status").Spinner
local state = ui.shared("astra", {} :: any)
local panel = ui.shared("astra.panel", "")
local folded = ui.state("remote_tabs_folded", false)
local M = {}

local rows = ui.computed(function()
	local s = state:get()
	return if s.j and s.j.machine then s.j.machine.shared_tabs or {} else {}
end)

local byId = ui.computed(function()
	local lookup = {}
	for _, tab in rows:get() do lookup[tab.id] = tab end
	return lookup
end)

function M.keys(): { string }
	local tabs = rows:get()
	if #tabs == 0 then return {} end
	local keys = { "" }
	if not folded:get() then
		for _, tab in tabs do table.insert(keys, tab.id) end
	end
	return keys
end

local function open(id: string?)
	local s = state:peek()
	local machine = s.j and s.j.machine
	local tab = if id then byId:peek()[id] else nil
	if not machine or (id and not tab) then return end
	ui.invoke("astra", { token = s.token, op = if id then "shared_open" else "shared_open_all",
		arg = { id = id, panel = if tab then tab.panel else nil, version = machine.shared_version } })
	if id then
		require("@app/screens/rig").close()
		panel:set("")
	end
end

local function header(): Node
	return ui.row {
		w_full = true, h = 24, gap = 2, items = "center",
		ui.button {
			id = "remote-tabs", label = "Remote tabs", grow = 1, min_w = 0, h = 24, px = 5, py = 0,
			items = "center", gap = 5, rounded = "$radius.sm", bg = "#00000000",
			color = "$text.secondary", hover = { bg = "$hover", color = "$text.primary" },
			on_click = function() folded:set(not folded:peek()) end,
			ds.Icon { name = function() return if folded:get() then "alt-arrow-right" else "alt-arrow-down" end, size = 12 },
			ui.text { function() return "Tabs on " .. state:get().name end, literal = true, truncate = true, min_w = 0,
				text_size = "$font.size.xs", weight = "$font.weight.medium" },
			ui.text { function() return tostring(#rows:get()) end, text_size = "$font.size.xs", color = "$text.tertiary", tabular = true },
			ui.div { grow = 1 },
		},
		ui.show(function()
			for _, t in rows:get() do if not t.open then return true end end
			return false
		end, function()
			return ui.button {
				id = "open-remote-tabs", label = "Open all", h = 24, px = 6, py = 0, rounded = "$radius.sm",
				bg = "#00000000", color = "$text.secondary", hover = { bg = "$hover", color = "$text.primary" },
				on_click = function() open(nil) end,
				ui.text { "Open all", text_size = "$font.size.xs", weight = "$font.weight.medium" },
			}
		end),
	}
end

function M.row(id: string): Node
	if id == "" then return header() end
	local function current(): any
		return byId:get()[id] or {title = ""}
	end
	local function active(): boolean return current().selected == true end
	return ui.button {
		id = "remote-tab-" .. id, label = function() return current().title end,
		w_full = true, h = 24, pl = 22, pr = 8, py = 0, gap = 7, items = "center", rounded = "$radius.sm",
		bg = function() return if active() then "$hover" else "#00000000" end,
		color = function() return if active() then "$text.primary" else "$text.secondary" end,
		hover = { bg = "$hover", color = "$text.primary" }, on_click = function() open(id) end,
		ds.Icon { name = function() return if current().compose then "pen" else "chat-round-line" end, size = 13 },
		ui.text { function() return current().title end, literal = true, truncate = true, min_w = 0,
			grow = 1, text_size = "$font.size.sm" },
		ui.show(function() return current().active end, function()
			return Spinner { size = 12, ink = "$text.secondary" }
		end),
		ui.show(function() return current().open and not current().active end, function()
			return ds.Icon { name = "check", size = 12 }
		end),
	}
end

return M
