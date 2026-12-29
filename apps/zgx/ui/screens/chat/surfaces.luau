-- Jcode applets share Zeron's native transcript and theme. The Rust projection
-- supplies inert content and opaque button handles. Only a click sends a reply.
local ds = require("@ds")
local DataTable = require("@ds/data_table")
local Voice = require("@app/screens/chat/feedback_voice")
local desktop = ui.shared("astra", {})
local M = {}

function M.attach(messages, rows, j, owner, passive)
	-- Clean chat may have filtered the tool row. Keep the card in its turn
	-- by counting visible rows in the original, unfiltered session order.
	local visible, calls, anchors = {}, {}, {}
	for i, row in ipairs(rows) do visible[row.id] = i end
	local slot = 0
	for _, row in ipairs(j.rows or {}) do
		slot = visible[row.id] or slot
		anchors[row.id] = slot
		local tool = (row.detail or {}).tool
		if tool and tool.id then calls[tool.id] = slot end
	end
	local placed, replaced = {}, {}
	for _, card in ipairs(j.surfaces) do
		local a = card.anchor or {}
		local index = 0
		if a.kind == "tool_call" then
			index = calls[a.call_id] or anchors["tool:" .. a.call_id] or #rows
			local row = rows[index]
			local detail = row and row.detail or {}
			local tool = detail.tool or {}
			if row and (tool.id == a.call_id or row.id == "tool:" .. a.call_id)
				and (detail.name or tool.name) == "applet" and not detail.failed and not tool.is_error then
				replaced[index] = true
			end
		elseif a.kind == "after_message" then
			index = anchors[a.message_id] or anchors["stream:" .. a.message_id] or #rows
		end
		local key = tostring(owner) .. "/surface/" .. card.id
		local block = { id = key, kind = "jcode_surface", card = card, token = owner, session = j.session_id,
			passive = passive or j.read_only, tasks = (j.todos or {}).todos }
		placed[index] = placed[index] or {}
		table.insert(placed[index], { id = key, role = "assistant", text = "", blocks = { block } })
	end
	for i = #rows, 0, -1 do
		if placed[i] then
			if replaced[i] then table.remove(messages, i) end
			for n, card in ipairs(placed[i]) do
				table.insert(messages, if replaced[i] then i + n - 1 else i + n, card)
			end
		end
	end
end

local colors = {
	dim = "$text.secondary", accent = "$accent", success = "$zeron.tone.success.ink",
	warning = "$zeron.tone.warning.ink", danger = "$danger",
}

local function words(text, style, tone)
	local title = style == "heading" or style == "title"
	return ui.text {
		text, literal = true, wrap = true, min_w = 0, selectable = true,
		font = if style == "mono" then "$font.mono" else "$font.sans",
		color = colors[tone] or "$text.primary",
		weight = if title then "$font.weight.medium" else nil,
		text_size = if style == "caption" then "$font.size.xs" else "$font.size.sm",
	}
end

local function line()
	return ui.div { w_full = true, h = 1, bg = "$border.subtle", shrink = 0 }
end

local function button(label, tone, action, id, pending)
	return ds.Button {
		id = id, size = "sm", tone = tone, on_click = action, label = label,
		disabled = action == nil or pending, min_w = 0,
		ui.text { label, literal = true, min_w = 0, truncate = true, text_size = "$font.size.sm" },
	}
end

local picture = ui.component(function(props)
	local bitmap = ui.use_state(nil)
	local failed = ui.use_state(false)
	ui.decode_image(props.data):after(function(image) bitmap:set(image) end, function() failed:set(true) end)
	return ui.column {
		w_full = true,
		ui.show(failed, function() return words(props.label, "caption", "dim") end),
		ui.image { src = bitmap, fit = "contain", label = props.label, h = 180, w_full = true },
	}
end)

local function bind(node, ctx)
	if node.bind then
		local initial = node.value
		if node.kind == "input" then
			local label = table.concat({ node.bind, node.caption or "", node.placeholder or "" }, " ")
			if Voice.sensitive(label) then return end
			ctx.voice[node.bind] = ctx.id .. "/" .. node.bind
			initial = initial or ""
		end
		if node.kind == "toggle" then initial = initial == true end
		if node.kind == "tabs" then initial = initial or node.options[1].value end
		ctx.values[node.bind] = ui.use_state(initial)
	end
	for _, child in ipairs(node.children or {}) do bind(child, ctx) end
	for _, tab in ipairs(node.options or {}) do
		for _, child in ipairs(tab.children or {}) do bind(child, ctx) end
	end
	if node.leading then bind(node.leading, ctx) end
end

local function item(node, ctx)
	local leading = node.leading
	local icon = leading and leading.kind == "text" and leading.text
	local known = icon == "check-circle" or icon == "clock-circle" or icon == "file-code"
	return ui.row {
		w_full = true, items = "center", gap = "$space.3", py = "$space.1",
		if known then ds.Icon { name = icon, color = colors[leading.tone] or "$text.secondary", size = 16 }
			elseif leading then ctx.render(leading) else nil,
		ui.column {
			grow = 1, min_w = 0, gap = "$space.1", words(node.title, "heading"),
			if node.subtitle then words(node.subtitle, "caption", "dim") else nil,
		},
		if node.badges and #node.badges > 0 then words(table.concat(node.badges, " · "), "caption", "dim") else nil,
		if node.meta then words(node.meta, "caption", "dim") else nil,
	}
end

local function content(node, ctx)
	local kind = node.kind
	local value = node.bind and ctx.values[node.bind]
	local function group(children, horizontal)
		local nodes = {}
		for i, child in ipairs(children) do nodes[i] = ctx.render(child) end
		if horizontal then
			return ui.row { w_full = true, gap = "$space.2", items = "center", flex_wrap = true, nodes }
		end
		return ui.column { w_full = true, gap = "$space.2", nodes }
	end
	if kind == "stack" then
		return group(node.children, node.axis == "horizontal")
	elseif kind == "card" then
		return ui.column {
			w_full = true, gap = "$space.2",
			if node.title then words(node.title, "heading") else nil,
			group(node.children),
		}
	elseif kind == "tabs" then
		return ui.column {
			w_full = true, gap = "$space.2",
			ds.Tabs { value = value, options = node.options, size = "sm", rule = true, label = node.caption or "Sections" },
			ui.presence(function() return value:get() end, function(key)
				for _, tab in ipairs(node.options) do
					if tab.value == key then return group(tab.children) end
				end
				return ui.div {}
			end, { w_full = true }),
		}
	elseif kind == "spacer" then return ui.div { h = 4, grow = 1 }
	elseif kind == "divider" then return line()
	elseif kind == "code" then
		if node.language == "diff" or node.language == "patch" then
			local _, lines = string.gsub(node.text, "\n", "")
			return ui.column { w_full = true, h = math.clamp((lines + 1) * 26 + 8, 56, 230),
				require("@app/screens/chat/turn_diff") { raw = node.text } }
		end
		return ui.column { w_full = true, p = "$space.2", rounded = "$radius.md", bg = "$zeron.secondary.bg",
			words(node.text, "mono") }
	elseif kind == "image" then
		return if node.data then picture(node) else words(node.label, "caption", "dim")
	elseif kind == "item" then return item(node, ctx)
	elseif kind == "tasks" then
		local tasks = ui.computed(function()
			local list = {}
			for i, task in ipairs(ctx.tasks() or {}) do
				if i > 100 then break end
				list[i] = task
			end
			return list
		end)
		return ui.column { w_full = true, words(node.title, "heading"),
			ui.show(function() return #tasks:get() == 0 end, function() return words("No tasks", "caption", "dim") end),
			ui.each(tasks, function(_, _, current)
				return item({ title = function() return current:get().content end,
					meta = function() return current:get().status end }, ctx)
			end, { w_full = true }) }
	elseif kind == "pairs" then
		local list = {}
		for i, pair in ipairs(node.rows) do
			list[i] = ui.row { w_full = true, gap = "$space.3", words(pair.key, nil, "dim"),
				ui.div { grow = 1 }, words(pair.value) }
		end
		return ui.column { w_full = true, gap = "$space.1", list }
	elseif kind == "table" then
		local columns = {}
		for i, label in ipairs(node.columns) do columns[i] = { label = label } end
		return DataTable { columns = columns, rows = #node.rows,
			cell = function(r, c) return words(node.rows[r][c]) end }
	elseif kind == "progress" then
		return ui.column { w_full = true, gap = "$space.1",
			if node.label then words(node.label, "caption", "dim") else nil,
			ds.ProgressBar { value = function() return node.value end, w_full = true, label = node.label } }
	elseif kind == "input" then
		if not value then return words("Sensitive fields are unavailable in replies.", "caption", "dim") end
		local editor = { value = value, label = node.caption, placeholder = node.placeholder,
			rows = 2, max_rows = 5, size = "sm", w_full = true, disabled = ctx.locked }
		return Voice.field(editor, ctx.voice[node.bind], node.multiline, function()
			local s = desktop:get()
			return ctx.locked or s.token ~= ctx.token or not s.j or s.j.session_id ~= ctx.session
		end)
	elseif kind == "toggle" then
		return ui.row { items = "center", gap = "$space.2",
			if not ctx.locked then ds.Switch { value = value, label = node.label }
				else words(if value:get() then "On" else "Off", "caption", "dim"),
			words(node.label) }
	elseif kind == "select" then
		return ds.Select { value = value, options = node.options, label = node.caption,
			size = "sm", w_full = true, disabled = ctx.locked }
	elseif kind == "button" or kind == "chip" then
		if kind == "chip" and not node.control then return words(node.label, "caption", node.tone) end
		return ctx.action(node)
	end
	return words(node.text, node.style, if kind == "error" then "danger" else node.tone)
end

function M.render(block)
	local first = block:peek()
	local card = first.card
	local root = card.view
	local title = if card.title ~= "" then card.title else root.title or "Interactive reply"
	local expanded = ui.use_state(false)
	local wanted = ui.shared("astra.show.card","")
	ui.effect(function()
		if first.passive or wanted:get() ~= first.id then return end
		local s = desktop:peek()
		if s.token == first.token and s.ade and s.ade.granted then expanded:set(true) end
		wanted:set("")
	end)
	local comment = ui.use_state(false)
	local sent = ui.use_state(card.notice == "Sent to Jcode")
	local ctx = { locked = first.passive or card.disabled, values = {}, tasks = function() return block:get().tasks end, voice = {},
		token = first.token, session = first.session, id = "surface/" .. card.id .. "/" .. card.revision }
	bind(root, ctx)
	local function pending()
		for _, id in pairs(ctx.voice) do if Voice.pending(id) then return true end end
		return false
	end
	local function send(node)
		local s = desktop:peek()
		if ctx.locked or pending() or not node.control or s.token ~= first.token or s.managed or not s.j or not s.j.online
			or s.j.read_only or s.j.session_id ~= first.session or block:peek().id ~= first.id then return end
		local live = false
		for _, c in ipairs(s.j.surfaces or {}) do
			if c.id == card.id and c.revision == card.revision and not c.disabled then live = true break end
		end
		if not live then return end
		local values = {}
		for key, value in pairs(ctx.values) do values[key] = value:peek() end
		ui.invoke("astra", { token = first.token, op = "command", arg = {
			kind = "surface", session = first.session, card = card.id, revision = card.revision,
			control = node.control, values = if next(values) then values else nil,
		} })
	end
	ctx.action = function(node, label, tone, on_click)
		local action = if node.control and not ctx.locked then on_click or function() send(node) end else nil
		local variant = if node.variant == "primary" or node.variant == "danger" then node.variant else "secondary"
		local text = if node.close then "Close card" else label or node.label
		return button(text, tone or variant, action, "surface-control-" .. (node.control or "blocked"), pending)
	end
	ctx.render = function(node)
		local body = content(node, ctx)
		if not node.control or node.kind == "button" or node.kind == "chip" then return body end
		local label = if node.kind == "error" then "Retry" elseif node.kind == "item" then node.title else "Send"
		return ui.column { w_full = true, gap = "$space.1", body,
			ui.row { ctx.action(node, label, "secondary") } }
	end
	local contentRows = if root.kind == "card" then table.clone(root.children) else { root }
	local subtitle
	if contentRows[1] and contentRows[1].style == "caption" then subtitle = table.remove(contentRows, 1).text end
	local actions = {}
	while #contentRows > 0 and contentRows[#contentRows].kind == "button" do
		table.insert(actions, 1, table.remove(contentRows))
	end
	local note, approve, changes
	for _, action in ipairs(actions) do
		if action.review == "approve" then approve = action elseif action.review == "changes" then changes = action end
	end
	if #actions == 2 and approve and changes then
		actions = { changes, approve }
		local last = contentRows[#contentRows]
		if last and last.kind == "input" and last.bind == "note" and ctx.values.note and not last.control and not last.value then
			note = table.remove(contentRows)
		end
	end
	local function footer()
		local buttons = {}
		for _, action in ipairs(actions) do
			local revise = note and action == changes
			table.insert(buttons, ctx.action(action, nil, if revise then "ghost" else nil,
				if revise then function() comment:set(true) end else nil))
		end
		local source = if first.passive then "Read only" elseif card.disabled then card.notice
			elseif card.forwarded then "Reply to agent" else "Reply to Jcode"
		return ui.column { gap = "$space.2", w_full = true, line(),
			ui.show(function() return not comment:get() and not sent:get() end, function()
				return ui.row {
					w_full = true, items = "center", gap = "$space.2", flex_wrap = true,
					words(source, "caption", "dim"), ui.div { grow = 1 }, buttons,
				}
			end),
			ui.show(comment, function()
				return ui.column { w_full = true, gap = "$space.2", ctx.render(note),
					ui.row { w_full = true, items = "center", gap = "$space.2",
						ui.div { grow = 1 }, button("Cancel", "ghost", function()
							ctx.values.note:set("")
							comment:set(false)
						end), ctx.action(changes, nil, "primary") } }
			end),
			ui.show(sent, function()
				return ui.row { w_full = true, items = "center", words("Sent to Jcode", "caption", "dim"),
					ui.div { grow = 1 }, button("Reopen", "ghost", function() sent:set(false) end) }
			end),
		}
	end
	local function panel(big)
		local body = {}
		for i, node in ipairs(contentRows) do body[i] = ctx.render(node) end
		return ui.column {
			w_full = true, max_w = if big then nil else 620, p = "$space.4", gap = "$space.3",
			bg = if big then "$zeron.dialog.solid" else "$zeron.secondary.bg",
			rounded = "$radius.xl", border = 1, border_color = "$border",
			ui.row {
				w_full = true, gap = "$space.3", items = "center",
				ui.div { w = 32, h = 32, items = "center", justify = "center", rounded = "$radius.md", bg = "$zeron.secondary.bg",
					ds.Icon { name = "document", size = 17, color = "$accent" } },
				ui.column { grow = 1, min_w = 0, gap = "$space.1", words(title, "heading"),
					words(subtitle or (if card.forwarded then "Agent reply" else "Jcode · Interactive reply"), "caption", "dim") },
				ds.IconButton { icon = if big then "close" else "expand-arrows",
					label = if big then "Close report" else "Expand report", tone = "quiet", size = "sm",
					disabled = if big then nil else pending,
					on_click = function() expanded:set(not big) end },
			},
			if #body > 0 then ui.scroll { w_full = true, max_h = if big then 470 else 310,
				ui.column { w_full = true, gap = "$space.2", body } } else nil,
			if #actions > 0 then footer() elseif card.notice then words(card.notice, "caption", "dim") else nil,
		}
	end
	return ui.column { w_full = true, panel(false),
		ui.modal { open = expanded, label = title, w = 820, p = 0,
			rounded = "$zeron.dialog.radius", bg = "$zeron.dialog.solid",
			build = function() return panel(true) end } }
end

return M
