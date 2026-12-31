-- A disclosure holds no results. All visible data is from the selected
-- event at the current cursor, including while replay moves backwards.
local S = require("@app/screens/chat/trace/style")
local ds = require("@ds")

local function block(d, field, label, color)
	local shown = ui.use_state(false)
	return ui.show(function() return d()[field] ~= nil and d()[field] ~= "" end, function()
		return ui.column { w_full = true, gap = "$space.1",
			ui.button {
				id = "trace-" .. field, h = 24, w_full = true, items = "center", gap = "$space.1",
				px = 0, py = 0, rounded = "$radius.sm", label = label, cursor = "pointer",
				bg = "#00000000", hover = { bg = "$hover" }, on_click = function() shown:toggle() end,
				ds.Icon { name = function() return if shown:get() then "alt-arrow-down" else "alt-arrow-right" end,
					size = 12, color = color or "$text.secondary" },
				S.caption(label, color),
			},
			ui.show(shown, function()
				return ui.column { w_full = true, p = "$space.2", rounded = "$radius.sm", bg = "$zeron.secondary.bg",
					S.text(function() return d()[field] or "" end) }
			end),
		}
	end)
end

local function detail(c, id)
	local function d()
		local record = c.data().detail
		return if record and record.id == id then record else {}
	end
	local function links() return c.page().links or {} end
	local function info()
		local t, l = d(), links()
		local parts = {}
		local function add(k, v)
			if v and v ~= "" then table.insert(parts, k .. tostring(v)) end
		end
		add("", S.timing(t))
		if t.exec_ms ~= t.start_ms and t.exec_ms then add("Execution at ", S.time(t.exec_ms, true)) end
		if l.actor or l.owner or l.recipient then
			add("Sender  ", l.sender)
			if l.owner ~= l.actor and l.owner ~= t.actor then add("Owner  ", l.owner) end
			if l.recipient ~= l.actor and l.recipient ~= l.owner then add("Recipient  ", l.recipient) end
			if l.actor and l.actor ~= t.actor then add("Executed by  ", l.actor) end
			if l.role ~= t.title then add("Role  ", l.role) end
		end
		if t.exit ~= nil then add("Exit  ", t.exit) end
		if not t.usage and (t.argument_tokens or t.result_tokens) then
			add("Tool tokens  ", (t.argument_tokens or "—") .. " in  ·  " .. (t.result_tokens or "—") .. " out")
		end
		return table.concat(parts, "\n")
	end
	local function jump(action, title, can)
		return ui.show(can, function()
			return S.chip(action .. "-jump", title, function() c.send(action, id) end, nil, "$zeron.tone.accent.ink")
		end)
	end
	local function allowed(name)
		return c.page().mode ~= "workflow" and table.find(d().jumps or {}, name) ~= nil
	end
	local function scope(field, kind)
		local function value() return d()[field] end
		return ui.show(function() return value() ~= nil and value() ~= "" end, function()
			local function lit() return c.data()[field] == value() end
			return S.chip("scope-" .. field, value, function()
				c.send(field, nil, if lit() then "" else value())
			end, lit, "$text.secondary", function()
				return (if lit() then "Clear " else "Filter by ") .. kind .. "  ·  " .. (value() or "")
			end)
		end)
	end
	local edges = ui.computed(function() return d().edges or {} end)
	return ui.column {
		id = "trace-detail", w_full = true, min_w = 0, gap = "$space.2", p = "$space.3",
		ui.row { items = "center", gap = "$space.1", w_full = true,
			ds.Icon { name = function() return S.icon(d()) end, color = function() return S.color(d()) end, size = 15 },
			S.caption(function() return S.status(d()) .. "  ·  " .. S.time(d().duration_ms, true) end, function() return S.color(d()) end, true),
			ui.show(function() return c.data().can_back == true end, function()
				return S.action("detail-back", "arrow-left", "Back", function() c.send("back") end)
			end),
			S.action("detail-close", "close", "Close details", function() c.send("dismiss_detail") end),
		},
		ui.text { function() return d().title or "" end, literal = true, w_full = true, wrap = true,
			weight = "$font.weight.semibold", text_size = "$font.size.sm", color = "$text.primary" },
		ui.show(function() return d().retry ~= nil end, function()
			return ds.Button { "View retry", id = "trace-retry", size = "sm", tone = "secondary",
				on_click = function() if d().retry then c.send("reveal", d().retry) end end }
		end),
		ui.row { w_full = true, items = "center", flex_wrap = true, gap = "$space.1",
			jump("turn", "Open turn", function() return d().kind == "turn" and not (c.data().replay or {}).active end),
			jump("open_session", function() return links().session_label or "Open executing session" end, function() return links().session == true end),
			jump("open_session", "Open agent chat", function() return allowed("session") end),
			jump("fleet", "Locate in Fleet", function() return links().fleet == true end),
			jump("message", "Jump to message", function() return allowed("message") end),
			jump("result", "View result", function() return allowed("result") end),
			jump("turn_diff", "Turn diff", function() return allowed("turn_diff") end),
		},
		S.text(info, "$text.secondary"),
		ui.show(function() return d().host ~= nil or d().actor ~= nil end, function()
			return ui.row { w_full = true, items = "center", gap = "$space.1", flex_wrap = true,
				scope("actor","agent"), scope("host","host") }
		end),
		require("@app/screens/chat/trace/usage").detail(c,d),
		ui.show(function() return d().description ~= nil end, function() return S.text(function() return d().description or "" end) end),
		ui.show(function() return d().command ~= nil end, function()
			return ui.column { w_full = true, p = "$space.2", rounded = "$radius.sm", bg = "$zeron.secondary.bg",
				S.text(function() return d().command or "" end) }
		end),
		ui.show(function()
			return c.page().mode == "workflow" and d().kind == "step" and not links().session and not (c.data().replay or {}).active
		end, function() return S.text("No verified session for this attempt.", "$text.tertiary") end),
		block(d, "error", "Error", "$danger"), block(d, "input", "Input"), block(d, "output", "Output"),
		ui.show(function() return d().truncated or (d().omitted or 0) > 0 end, function()
			return S.text("Preview only. Open the linked result for available pages.", "$text.secondary")
		end),
		ui.show(function() return #(d().files or {}) > 0 end, function()
			return S.text(function() return table.concat(d().files or {}, "\n") end)
		end),
		ui.show(function() return #edges:get() > 0 end, function()
			return ui.column { w_full = true, gap = "$space.1", S.rule(), S.caption("Connections"),
				ui.each(edges, function(link)
					local title = (if link.incoming then "←  " else "→  ") .. link.relation .. "  ·  " .. link.title
					return S.chip("link-" .. link.id, title, function() c.send("reveal", link.id) end, nil, "$text.primary", title)
				end, { key = function(t) return t.id .. "/" .. t.relation .. tostring(t.incoming) end, w_full = true }),
				ui.show(function() return (d().edges_omitted or 0) > 0 end, function()
					return S.caption(function() return tostring(d().edges_omitted) .. " more connections" end)
				end),
			}
		end),
	}
end

return function(c)
	return ui.presence(function() return c.data().selected end, function(id) return detail(c, id) end, { w_full = true })
end
