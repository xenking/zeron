-- Native OpenRig roots are separate from a session checkout. The Rust side
-- maps each click back to the exact machine, root and folder it displayed.
local ds = require("@ds")
local CodeEditor = require("@ds/code_editor")
local Syntax = require("@ds/syntax")
local Markdown = require("@ds/markdown")

local function bytes(n)
	if not n then return "–" end
	if n < 1024 then return tostring(n) .. " B" end
	if n < 1024 * 1024 then return string.format("%.1f KB", n / 1024) end
	return string.format("%.1f MB", n / (1024 * 1024))
end

local function title(host)
	return if host == "" then "This Mac" else host
end

local function line()
	return ui.div { h = 1, w_full = true, shrink = 0, bg = "$border.subtle" }
end

local function rail()
	return ui.div { w = 1, h_full = true, shrink = 0, bg = "$border.subtle" }
end

local function icon(glyph, label, id, click, disabled)
	return ds.IconButton { icon = glyph, id = "rig-files-" .. id, label = label, tooltip = label,
		on_click = click, disabled = disabled, size = "sm", tone = "quiet" }
end

local function action(label, id, click, primary, disabled)
	return ds.Button { label, label = label, id = "rig-files-" .. id, on_click = click,
		size = "sm", tone = if primary then "primary" else "ghost", disabled = disabled }
end

local function caption(text)
	return ds.Text { text, style = "caption", tone = "secondary", truncate = true, min_w = 0 }
end

local function location(text, symbol, id, click, selected, writable, disabled)
	return ui.button {
		id = "rig-files-" .. id, label = text, on_click = click, disabled = disabled, h = 32, w_full = true,
		bg = if selected then "$zeron.menu.selected" else "#00000000", hover = { bg = "$hover" },
		px = "$space.2", gap = "$space.2", items = "center", rounded = "$radius.md", cursor = "pointer",
		ds.Icon { name = symbol, size = 15, color = "$text.secondary" },
		ds.Text { text, style = "caption", truncate = true, grow = 1, min_w = 0 },
		if writable then ds.Icon { name = "pen", size = 12, color = "$text.tertiary" } else nil,
	}
end

local function locations(c)
	local s, nodes = c.s, {}
	local here = s.folder and s.folder.location
	local function add(node) table.insert(nodes, node) end
	local function choose(kind, name)
		c.nav:set(false)
		c.send(kind, { name = name })
	end
	for i, pin in ipairs(s.pins or {}) do
		if pin.host == s.host then
			if #nodes == 0 then add(caption("Pinned")) end
			local text = if pin.path == "" then pin.root.name else pin.root.name .. "/" .. pin.path
			add(location(text, "folder-with-files", "pinned-" .. i, function()
				c.nav:set(false)
				c.send("pinned", { index = i - 1 })
			end, here and here.path == pin.path and here.root.name == pin.root.name, false, c.locked))
		end
	end
	local function machine(id, index)
		local active = id == s.host
		add(location(title(id), if id == "" then "monitor" else "remote-server", "host-" .. index,
			function() choose("host", id) end, false, false, c.locked))
		if not active then return end
		for i, root in ipairs(s.roots or {}) do
			add(location(root.name, "folder", "root-" .. i, function() choose("root", root.name) end,
				here and here.path == "" and here.root.name == root.name, root.writes, c.locked))
		end
	end
	machine("", 0)
	for i, host in ipairs(s.hosts or {}) do machine(host.id, i) end
	return ui.scroll { grow = 1, min_h = 0, h_full = true, min_w = 0, w_full = true,
		ui.column { w_full = true, p = "$space.2", gap = "$space.1", nodes,
			ui.row { w_full = true, items = "center", pt = "$space.2",
				action("Machines", "machines", function() c.send("machines") end, false, c.locked),
				ui.div { grow = 1 },
				icon("refresh", "Refresh folders", "refresh-roots", function() c.send("roots") end, c.locked),
			},
		},
	}
end

local function files(c)
	local s, folder = c.s, c.s.folder
	if not folder then
		return ui.column { grow = 1, min_h = 0, min_w = 0, h_full = true, items = "center", justify = "center",
			gap = "$space.3", p = "$space.4",
			ds.Icon { name = if s.notice ~= "" then "wifi-off" else "folder", size = 24, color = "$text.secondary" },
			ds.Text { if s.busy then "Checking folders…" elseif s.notice ~= "" then s.notice else "No shared folders",
				tone = "secondary", wrap = true },
			if not s.busy then action("Check again", "retry", function() c.send("roots") end) else nil,
		}
	end
	local sort = c.sort:peek()
	local key = string.sub(sort, 2)
	local asc = string.sub(sort, 1, 1) == "+"
	local function order(row)
		if key == "size" then return row.size or -1 end
		if key == "mtime" then return row.mtime or "" end
		return string.lower(row.name)
	end
	local list = table.clone(folder.entries or {})
	table.sort(list, function(a, b)
		if (a.kind == "dir") ~= (b.kind == "dir") then return a.kind == "dir" end
		local av, bv = order(a), order(b)
		if av == bv then return a.name < b.name end
		return if asc then av < bv else av > bv
	end)
	local function sortBy(field, label, w)
		return ui.button { id = "rig-files-sort-" .. field, label = "Sort by " .. label, cursor = "pointer",
			w = w, grow = if not w then 1 else nil, min_w = 0, h = 30, items = "center", justify = "start", gap = "$space.1",
			bg = "#00000000", hover = { bg = "$hover" }, rounded = "$radius.sm",
			on_click = function() c.sort:set((if key == field and asc then "-" else "+") .. field) end,
			caption(label), if key == field then ds.Icon { name = if asc then "alt-arrow-up" else "alt-arrow-down", size = 11 } else nil,
		}
	end
	local rows = {}
	local dates = c.listWidth >= 402
	local sizes = c.listWidth >= 285
	for i, entry in ipairs(list) do
		local dir = entry.kind == "dir"
		local chosen = s.doc and s.doc.name == entry.name
		local function open(quick)
			c.quick:set(quick)
			c.send("open", { name = entry.name })
		end
		local glyph = if dir then "folder" elseif entry.kind == "other" then "arrow-up-right"
			elseif string.match(entry.name, "%.png$") or string.match(entry.name, "%.svg$") then "gallery" else "document"
		local date = entry.mtime or ""
		table.insert(rows, ui.row {
			w_full = true, h = 34, min_w = 0, items = "center", rounded = "$radius.md",
			bg = if chosen then "$zeron.menu.selected" else "#00000000", hover = { bg = "$hover" },
			ui.button { id = "rig-files-open-" .. i, label = "Open " .. entry.name, disabled = c.locked,
				grow = 1, basis = 0, h_full = true, min_w = 0, gap = "$space.2", items = "center",
				pl = "$space.2", bg = "#00000000", cursor = "pointer", on_click = function() open(false) end,
				ds.Icon { name = glyph, size = 16, color = if dir then "$accent" else "$text.secondary" },
				ds.Text { entry.name, grow = 1, min_w = 0, style = "caption", truncate = true },
				if dates then ds.Text { string.sub(date, 1, 10), w = 94, style = "caption", tone = "secondary", truncate = true } else nil,
				if sizes then ds.Text { bytes(entry.size), w = 73, style = "caption", tone = "secondary", truncate = true } else nil,
			},
			icon(if dir then "alt-arrow-right" else "eye", (if dir then "Enter " else "Quick look at ") .. entry.name,
				"preview-" .. i, function() open(not dir) end, c.locked),
		})
	end
	return ui.column { basis = 0, grow = 1, min_w = 0, min_h = 0, h_full = true, px = "$space.2",
		ui.row { w_full = true, items = "center", pl = "$space.2",
			sortBy("name", "Name"), if dates then sortBy("mtime", "Changed", 102) else nil,
			if sizes then sortBy("size", "Size", 73) else nil, ui.div { w = 28 },
		},
		ui.scroll { w_full = true, grow = 1, min_h = 0,
			ui.column { w_full = true, rows, if #rows == 0 then caption("Empty folder") else nil },
		},
		line(),
		ui.row { w_full = true, h = 34, gap = "$space.2", items = "center",
			caption(if folder.truncated then tostring(#rows) .. " shown" elseif #rows == 1 then "1 item" else tostring(#rows) .. " items"),
			ui.div { grow = 1 },
			ds.Icon { name = if folder.location.root.writes then "pen" else "shield-check", size = 13, color = "$text.secondary" },
			caption(if folder.location.root.writes then "Text edits allowed" else "Read only"),
		},
	}
end

local picture = ui.component(function(doc)
	local bitmap = ui.use_state(nil)
	local failed = ui.use_state(false)
	ui.decode_image(doc.image):after(function(source) bitmap:set(source) end, function() failed:set(true) end)
	return ui.column { w_full = true, min_h = 0, grow = 1, p = "$space.3",
		ui.show(failed, caption("Preview unavailable")),
		ui.show(function() return bitmap:get() ~= nil end, function()
			return ui.image { id = "rig-files-image", src = bitmap:peek(), label = doc.name, fit = "contain",
				decode = "sync", w_full = true, grow = 1, min_h = 0 }
		end),
	}
end)

-- Keep a single unsaved edit across place changes in this window, never on disk.
-- The Rust editor identity changes on every Edit and survives a compare operation.
local buffer = ui.shared("astra.rig-files.text", "")
local editor = 0
local previous = nil
local function document(c)
	local s, doc = c.s, c.s.doc
	local editing = s.editing
	local function save()
		if editing and s.editor == editor and not s.busy and not s.conflict and buffer:peek() ~= doc.content then
			c.send("save", { content = buffer:peek() })
		end
	end
	local function body()
		if doc.image then return picture { image = doc.image, name = doc.name } end
		if not editing and string.match(string.lower(doc.name), "%.md$") and #doc.content < 65536 then
			return ui.scroll { grow = 1, w_full = true, min_h = 0,
				ui.column { w_full = true, p = "$space.4", Markdown { text = doc.content } } }
		end
		local value = if editing then buffer else ui.use_state(doc.content)
		return CodeEditor { value = value, language = Syntax.language(doc.path), label = doc.name, status = false,
			readonly = not editing or s.busy, wrap = true, line_numbers = true, defer_save = true, on_save = save,
			grow = 1, w_full = true, min_h = 0 }
	end
	local function choices()
		return ui.row { w_full = true, h = 42, items = "center", justify = "end", gap = "$space.1", px = "$space.2",
			action("Cancel", "cancel", function() c.send("cancel") end, false, s.busy),
			if previous then action("Restore my draft", "restore", function() buffer:set(previous) end, false, s.busy) else nil,
			if s.conflict then
				if s.latest and s.latest.editable then action("Start from latest", "use-latest", function()
					previous = buffer:peek()
					buffer:set(s.latest.content)
					c.send("use_latest")
				end, false, s.busy)
				else action("View latest", "latest", function() c.send("latest") end, false, s.busy)
			else action("Save", "save", save, true, function() return s.busy or buffer:get() == doc.content end),
		}
	end
	return ui.column { grow = 1, basis = 0, h_full = true, min_h = 0, min_w = 0,
		ui.row { w_full = true, items = "center", gap = "$space.2", h = 39, px = "$space.3",
			ds.Icon { name = "document", size = 16, color = "$text.secondary" },
			ds.Text { doc.name, style = "caption", weight = "$font.weight.medium", truncate = true, min_w = 0, grow = 1 },
			if doc.editable and not editing then action("Edit", "edit", function() c.send("edit") end, false, s.busy) else nil,
			if c.split then icon("expand-arrows", "Open in center", "expand", function() c.quick:set(false) end) else nil,
			if not editing then icon("close", "Close preview", "close", function() c.send("close") end, s.busy) else nil,
		},
		line(),
		if s.latest then ui.scroll { w_full = true, max_h = 132,
			ui.column { w_full = true, p = "$space.3", gap = "$space.2", caption("Latest on " .. title(s.host)),
				ds.Text { s.latest.content, style = "mono", selectable = true, wrap = true, w_full = true } } } else nil,
		body(), line(),
		if editing then choices() else ui.row { w_full = true, items = "center", gap = "$space.2", px = "$space.3", h = 34,
			ds.Icon { name = if doc.editable then "pen" else "shield-check", size = 13, color = "$text.secondary" },
			caption(title(s.host) .. " · " .. (if doc.limited then "Partial preview" elseif s.notice == "Saved" then "Saved" elseif doc.editable then "Can edit" else "Read only")),
			ui.div { grow = 1 }, caption(bytes(doc.size)),
		},
	}
end

return ui.component(function(p)
	local function state() return p.state:get().rig_files end
	local ref = ui.ref()
	local sort = ui.use_state("+name")
	local quick = ui.use_state(false)
	local nav = ui.use_state(false)
	local started = false
	ui.effect(function()
		local s = state()
		if not s then return end
		if not s.editing and editor ~= 0 then
			buffer:set("")
			editor, previous = 0, nil
		elseif s.editing and s.doc and s.editor ~= editor then
			buffer:set(s.doc.content)
			editor, previous = s.editor, nil
		end
		if started or s.busy then return end
		started = true
		local target = if p.ref then p.ref() else nil
		if s.editing then return end
		if target or not s.started then
			p.fire("rig_files", { action = "roots", stamp = s.stamp, root = target and target.root, path = target and target.path })
		end
	end)
	local function mode()
		local s = state()
		if not s then return nil end
		local width = ref.width or 0
		return table.concat({ tostring(s.stamp), sort:get(), tostring(quick:get()), tostring(nav:get()),
			if width >= 1050 then "wide" elseif width >= 872 then "pair" elseif width >= 680 then "base"
			elseif width >= 402 then "small" else "tiny" }, "/")
	end
	return ui.column { ref = ref, grow = 1, w_full = true, min_w = 0, min_h = 0, h_full = true,
		ui.presence(mode, function()
			local s, width = state(), ref.width or 0
			local function send(actionName, arg)
				local current = p.state:peek().rig_files
				if not current or s.stamp ~= current.stamp or current.busy then return end
				local args = arg or {}
				args.stamp, args.action = s.stamp, actionName
				p.fire("rig_files", args)
			end
			local narrow = width < 680
			local split = s.doc and width >= 872 and quick:peek() and not s.editing
			local loc = s.folder and s.folder.location
			local c = { s = s, send = send, locked = s.busy or s.editing, sort = sort, quick = quick, nav = nav, split = split,
				listWidth = (width - (if narrow then 0 else 190)) / (if split then 2 else 1) }
			return ui.row { w_full = true, grow = 1, min_w = 0, min_h = 0, h_full = true,
				if not narrow then ui.column { w = 188, h_full = true, shrink = 0, locations(c) } else nil,
				if not narrow then rail() else nil,
				ui.column { grow = 1, basis = 0, min_w = 0, min_h = 0, h_full = true,
					ui.row { w_full = true, px = "$space.2", items = "center", gap = "$space.1", h = 40,
						if narrow then icon("list", "Locations", "locations", function() nav:set(not nav:peek()) end) else nil,
						if not narrow then ds.Icon { name = if s.host == "" then "monitor" else "remote-server", size = 14 } else nil,
						caption(title(s.host)),
						if loc then ds.Icon { name = "alt-arrow-right", size = 13 } else nil,
						if loc then action(loc.root.name, "top", function() send("root", {name = loc.root.name}) end, false, c.locked) else nil,
						if loc and loc.path ~= "" then icon("alt-arrow-up", "Parent folder", "up", function() send("up") end, c.locked) else nil,
						ds.Text { if loc then loc.path else "", style = "caption", min_w = 0, grow = 1, truncate = true },
						if loc then icon("refresh", "Refresh folder", "refresh", function() send("refresh") end, c.locked) else nil,
						if loc then icon(if s.pinned then "star-bold" else "star", if s.pinned then "Unpin folder" else "Pin folder",
							"pin", function() send("pin") end, c.locked) else nil,
					},
					line(),
					if s.folder and s.notice ~= "" and s.notice ~= "Saved" then ui.row { w_full = true, p = "$space.2", caption(s.notice) } else nil,
					if narrow and nav:peek() then locations(c) else ui.row { grow = 1, basis = 0, min_w = 0, min_h = 0, w_full = true,
						if not s.doc or split then files(c) else nil,
						if split then rail() else nil,
						if s.doc then document(c) else nil,
					},
				},
			}
		end, { w_full = true, grow = 1, min_h = 0, min_w = 0 }),
	}
end)
