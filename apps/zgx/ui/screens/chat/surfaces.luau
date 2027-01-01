-- Jcode applets share Zeron's native transcript and theme. The Rust projection
-- supplies inert content and opaque button handles. Only a click sends a reply.
local ds = require("@ds")
local Layout = require("@app/screens/chat/express_layout")
local Choice = require("@app/screens/chat/express_choice")
local parse = require("@app/screens/chat/express_value")
local bundled = require("@ds/icon_svgs")
local DataTable = require("@ds/data_table")
local Voice = require("@app/screens/chat/feedback_voice")
local desktop = ui.shared("astra", {})
local M = {}
-- The transcript unmounts cards when switching tabs or virtualizing rows.
-- Rust reissues action handles on each revision. Only a compatible form
-- can reuse its local draft key. Never migrate a submitted reply.
local drafts, editing = {}, {}
local function draft_key(card)
	return card.draft_key or "surface/" .. card.id .. "/" .. card.revision
end
-- The pin borrows the same form as the transcript. Only an opaque
-- row key is reactive. Field values never leave the window.
local inspector = ui.shared("astra.panel", "")
local selected = ui.state("chat.jcode.pinned_report", "")
local pinned, report, refreshing

local function dock(owner)
	if pinned and not pinned.row then pinned.remember() end
	pinned, refreshing = owner, nil
	ui.batch(function()
		selected:set(if owner then owner.first.id else "")
		if owner then inspector:set("Report") elseif inspector:peek() == "Report" then inspector:set("") end
	end)
end

function M.install()
	local route = require("@app/screens/shell/route")
	ui.effect(function()
		if selected:get() == "" or not pinned then return end
		local s, first = desktop:get(), pinned.first
		if inspector:get() ~= "Report" or route.current:get().name == "settings" then
			dock(nil)
			return
		end
		if pinned.current(s) then return end
		-- A pinned row can be off screen. Keep it pinned across the same
		-- validated form, even when there is no transcript editor to borrow.
		if not first.html and first.token == s.token and s.j and s.j.online
			and not s.j.read_only and not s.managed and s.j.session_id == first.session then
			for _, card in ipairs(s.j.surfaces or {}) do
				if card.draft_key == draft_key(first.card) and not card.disabled then
					pinned.remember(true)
					local block = {id = first.token .. "/surface/" .. card.id, token = first.token,
						session = first.session, card = card}
					-- Component state must be allocated by a mounted view.
					refreshing = block
					selected:set(block.id)
					return
				end
			end
		end
		dock(nil)
	end)
end

local function refresh_pin(id)
	if refreshing and refreshing.id == id then
		pinned = editing[refreshing.card.draft_key] or report(refreshing)
		refreshing = nil
	end
end

function M.pinned()
	return ui.presence(function() return selected:get() end, function(id)
		refresh_pin(id)
		if not pinned or pinned.first.id ~= id then return ui.div {} end
		local folded = ui.use_state(false)
		local owner = pinned
		local function height()
			return if folded:get() then 36 else math.clamp(((ui.window.size:get() or {}).height or 720)*0.4,110,360)
		end
		return ui.column { id = "report-dock", w_full = true, h = height, px = "$space.2",
			pt = "$space.1", overflow = "hidden", shrink = 0,
			ui.show(function() return folded:get() end, function()
				return ui.row { w_full = true, items = "center", gap = "$space.1",
					ds.Button { id = "unfold-report", label = "Show pinned report", size = "sm", tone = "ghost",
						on_click = function() folded:set(false) end, grow = 1, min_w = 0, justify = "start",
						ds.Icon { name = "pin", size = 14 },
						ui.text { owner.first.card.title or "Pinned report", literal = true, truncate = true },
						ds.Icon { name = "alt-arrow-up", size = 12 } },
					ds.IconButton { icon = "close", label = "Return report to chat", size = "sm", tone = "quiet",
						on_click = function() if owner == pinned then dock(nil) end end },
				}
			end, function() return owner.panel("dock",folded) end),
			ui.div { h = 1, w_full = true, shrink = 0, bg = "$border.subtle" },
		}
	end, { w_full = true, min_h = 0 })
end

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
		-- Save the caret before the virtual list tears down the old editor.
		local previous = card.draft_key and editing[card.draft_key]
		if previous and previous.first.token == owner and previous.first.session == j.session_id
			and previous.first.card.id ~= card.id and not passive then previous.remember(true) end
		local a = card.anchor or {}
		local index = 0
		if a.kind == "tool_call" then
			index = calls[a.call_id] or anchors["tool:" .. a.call_id]
			if index == nil then continue end
			local row = rows[index]
			local detail = row and row.detail or {}
			local tool = detail.tool or {}
			if row and (tool.id == a.call_id or row.id == "tool:" .. a.call_id)
				and (detail.name or tool.name) == "applet" and not detail.failed and not tool.is_error then
				replaced[index] = true
			end
		elseif a.kind == "after_message" then
			index = anchors[a.message_id] or anchors["stream:" .. a.message_id]
			if index == nil then continue end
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
		w_full = true, min_w = 0, max_w = if props.width then math.clamp(props.width, 24, 760) else nil,
		ui.show(failed, function() return words(props.label, "caption", "dim") end),
		ui.image { src = bitmap, fit = "contain", label = props.label,
			h = math.clamp(props.height or 180, 24, 360), w_full = true },
	}
end)

local function bind(node, ctx)
	if node.bind then
		local initial = node.value
		if node.kind == "input" then
			local label = table.concat({ node.bind, node.caption or "", node.placeholder or "" }, " ")
			if Voice.sensitive(label) then return end
			if node.mode ~= "number" then ctx.voice[node.bind] = ctx.id .. "/" .. node.bind end
			initial = if initial ~= nil then tostring(initial) else ""
		end
		if node.kind == "toggle" then initial = initial == true end
		if node.kind == "tabs" then initial = initial or node.options[1].value end
		if node.mode == "multiple" then initial = initial or {} end
		ctx.fields[node.bind] = node
		ctx.initial[node.bind] = initial
		ctx.values[node.bind] = ui.use_state(initial)
	end
	for _, child in ipairs(node.children or {}) do bind(child, ctx) end
	for _, tab in ipairs(node.options or {}) do
		for _, child in ipairs(tab.children or {}) do bind(child, ctx) end
	end
	if node.leading then bind(node.leading, ctx) end
end

local function icon(name, tone)
	-- Icon paths never come from an applet. Only Zeron's bundled glyphs may
	-- be used by name. Common semantic aliases match Jcode's icon vocabulary.
	local aliases = { check = "check-circle", success = "check-circle", clock = "clock-circle",
		file = "file-code", warning = "danger-triangle", error = "close-circle", info = "info-circle" }
	local id = aliases[name] or name
	if id and bundled[id] then
		return ds.Icon { name = id, color = colors[tone] or "$text.secondary", size = 16 }
	end
	return words(name or "", "caption", tone or "dim")
end

local function item(node, render, click)
	local badges = {}
	for i, label in ipairs(node.badges or {}) do
		badges[i] = ds.Badge { label, size = "sm", max_w = 118 }
	end
	local leading = node.leading
	local row = {
		min_w = 0, w_full = true, items = "center", gap = "$space.3", py = "$zeron.space.tight",
		bg = if node.emphasized then "$zeron.tone.accent.wash" else "#00000000",
		rounded = "$radius.md", px = "$space.1",
		if leading and leading.kind == "image" then ui.column { w = 32, h = 32, shrink = 0,
			if leading.data then picture { data = leading.data, label = leading.label, height = 32 } else icon("gallery") }
			elseif leading then render(leading) else nil,
		ui.column {
			grow = 1, basis = 0, min_w = 0, gap = "$space.1",
			words(node.title, "heading"),
			if node.subtitle then words(node.subtitle, "caption", "dim") else nil,
			if #badges > 0 then ui.row { min_w = 0, gap = "$space.1", flex_wrap = true, badges } else nil,
		},
		if node.meta then ui.text { node.meta, literal = true, min_w = 0, max_w = "36%", wrap = true,
			text_size = "$font.size.xs", font = "$font.mono", color = "$text.secondary", tabular = true } else nil,
		if click then ds.Icon { name = "alt-arrow-right", size = 13, color = "$text.secondary" } else nil,
	}
	if not click then return ui.row(row) end
	row.id = "surface-control-" .. node.control
	row.label = node.title
	row.on_click = click
	row.hover = { bg = "$hover" }
	row.cursor = "pointer"
	return ui.button(row)
end

local function children(list, render)
	local nodes = {}
	for i, child in ipairs(list) do nodes[i] = render(child) end
	return nodes
end

-- Ask reuses the inert parts only. It resolves its fields through the
-- pending decision, with no access to an applet, session or action token.
function M.presentation(node, render)
	local kind = node.kind
	if kind == "stack" or kind == "grid" or kind == "scroll" or kind == "list" then
		return Layout[kind](node, children(node.children, render))
	elseif kind == "card" then
		return ui.column {
			min_w = 0, w_full = true, gap = "$space.2", p = "$space.3", bg = "$zeron.secondary.bg", rounded = "$radius.lg",
			if node.title then words(node.title, "heading") else nil,
			children(node.children, render),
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
	elseif kind == "icon" then return icon(node.name, node.tone)
	elseif kind == "item" then return item(node, render)
	elseif kind == "pairs" then
		local list = {}
		for i, pair in ipairs(node.rows) do
			list[i] = ui.row { w_full = true, gap = "$space.3", items = "start",
				ui.column { grow = 1, min_w = 0, words(pair.key, nil, "dim") },
				ui.column { max_w = "64%", min_w = 0, words(pair.value) } }
		end
		return ui.column { w_full = true, gap = "$space.1", list }
	elseif kind == "table" then
		local columns = {}
		for i, label in ipairs(node.columns) do columns[i] = { label = label } end
		return ui.scroll_x { w_full = true, wheel_across = true, fade_x = { 8, 10 }, fade_overflow = true,
			ui.column { min_w = "100%", w = #columns * 112, px = "$space.3",
				DataTable { columns = columns, rows = #node.rows,
					cell = function(r, c) return words(node.rows[r][c]) end } } }
	elseif kind == "progress" then
		return ui.column { w_full = true, gap = "$space.1",
			if node.label then words(node.label, "caption", "dim") else nil,
			ds.ProgressBar { value = if node.value ~= nil then function() return node.value end else nil,
				w_full = true, label = node.label } }
	elseif kind == "chip" then
		return ds.Badge { node.label, size = "md", color = colors[node.tone], max_w = 218 }
	end
	return words(node.text or "", node.style, if kind == "error" then "danger" else node.tone)
end

local function content(node, ctx)
	local kind = node.kind
	local value = node.bind and ctx.values[node.bind]
	if kind == "tabs" then
		return ui.column {
			w_full = true, min_w = 0, gap = "$space.2",
			ui.scroll_x { w_full = true, wheel_across = true, fade_x = { 8, 12 }, fade_overflow = true,
				ui.column { min_w = "100%",
					ds.Tabs { value = value, options = node.options, size = "sm", rule = true, label = node.caption or "Sections" } } },
			ui.presence(function() return value:get() end, function(key)
				for _, tab in ipairs(node.options) do
					if tab.value == key then return ui.column { w_full = true, gap = "$space.2", children(tab.children, ctx.render) } end
				end
				return ui.div {}
			end, { w_full = true }),
		}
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
					meta = function() return current:get().status end }, ctx.render)
			end, { w_full = true }) }
	elseif kind == "input" then
		if not value then return words("Sensitive fields are unavailable in replies.", "caption", "dim") end
		local editor = { value = value, label = if node.required then node.caption .. " *" else node.caption, placeholder = node.placeholder,
			rows = 2, max_rows = 5, size = "sm", w_full = true, disabled = ctx.locked }
		local ref = ui.ref()
		editor.input_ref = ref
		editor.on_focus_change = function(here)
			if here then ctx.focus = { key = node.bind, ref = ref }
			elseif ctx.focus and ctx.focus.ref == ref then ctx.focus = nil end
		end
		local caret = ctx.caret
		if caret and caret.key == node.bind then
			ctx.caret = nil
			ui.after(0, function()
				local el, s = ref:peek(), desktop:peek()
				if not el or s.token ~= ctx.token or not s.j or s.j.session_id ~= ctx.session
					or s.recording or (s.j.decisions or {})[1] or ctx.focus then return end
				el:focus({ scroll = false })
				if caret.a then el:set_selection(caret.a, caret.b) end
			end)
		end
		if node.mode == "number" then return ds.TextField(editor) end
		if not ctx.locked and not ctx.forwarded and table.find((desktop:peek().j or {}).capabilities or {}, "reply_attachments_v1") then
			editor.reply = {scope="report", key=ctx.id .. "/" .. node.bind, button="attach-" .. ctx.voice[node.bind]}
		end
		return Voice.field(editor, ctx.voice[node.bind], node.multiline, function()
			local s = desktop:get()
			return ctx.locked or s.token ~= ctx.token or not s.j or s.j.session_id ~= ctx.session
		end)
	elseif kind == "toggle" then
		local name = node.caption or node.label
		return ui.row { items = "center", gap = "$space.2",
			if not ctx.locked then ds.Switch { value = value, label = name }
				else words(if value:peek() then "On" else "Off", "caption", "dim"),
			words(name) }
	elseif kind == "select" then
		return ui.column { w_full = true, min_w = 0, gap = "$space.2",
			if node.caption then words(node.caption .. (if node.required then " *" else ""), nil, "dim") else nil,
			Choice { value = value, options = node.options, label = node.caption, locked = ctx.locked,
				multiple = node.mode == "multiple", dropdown = node.mode == "dropdown", required = node.required or not node.caption } }
	elseif kind == "button" or (kind == "chip" and node.control) then
		return ctx.action(node)
	end
	return M.presentation(node, ctx.render)
end

report = function(first)
	local card = first.card
	local root = card.view
	local title = if not first.html and (card.title == "" or card.title == "Applet") then root.title or "Interactive reply" else card.title
	local owner = { first = first, title = title, expanded = ui.use_state(false) }
	local offset = ui.use_state(0)
	local comment = ui.use_state(false)
	local attempted = ui.use_state(false)
	local sent = ui.use_state(card.notice == "Sent to Jcode")
	local sending = ui.use_state(false)
	local ctx = { forwarded = card.forwarded, locked = first.passive or card.disabled, values = {}, fields = {}, voice = {}, initial = {},
		token = first.token, session = first.session, id = draft_key(card) }
	function ctx.tasks()
		if owner == pinned then return (desktop:get().j.todos or {}).todos end
		return owner.row and owner.row:get().tasks
	end
	bind(root, ctx)
	local function current(s)
		if s.token ~= first.token or s.managed or not s.j or not s.j.online
			or s.j.read_only or s.j.session_id ~= first.session then return false end
		if first.html then
			for _, row in ipairs(s.j.rows or {}) do
				local doc = row.html_report
				if doc and doc.session == first.session and doc.id == card.id then return true end
			end
			return false
		end
		for _, c in ipairs(s.j.surfaces or {}) do
			if c.id == card.id and c.revision == card.revision and not c.disabled then return true end
		end
		return false
	end
	owner.current = current
	if not ctx.locked and first.token and next(ctx.values) then
		editing[ctx.id] = owner
		for i = #drafts, 1, -1 do
			local d = drafts[i]
			if d.id == ctx.id and d.token == first.token and d.session == first.session then
				table.remove(drafts, i)
				comment:set(d.comment)
				offset:set(d.offset)
				sending:set(d.sending)
				ctx.caret = d.caret
				for key, cell in pairs(d.edits) do
					if ctx.values[key] then ctx.values[key]:set(cell.value) end
				end
				break
			end
		end
	end
	function owner.remember(refresh)
		if editing[ctx.id] ~= owner then return end
		editing[ctx.id] = nil
		local s = desktop:peek()
		if refresh then
			if sending:peek() then return end
		elseif s.token == first.token and not current(s) then return end
		local edits = {}
		for key, state in pairs(ctx.values) do
			local value = state:peek()
			if value ~= ctx.initial[key] then edits[key] = { value = value } end
		end
		if #ui.json.encode(edits) > 32 * 1024 then return end
		local focus = refresh and ctx.focus
		local ref = focus and focus.ref:peek()
		local caret
		if ref then
			local a,b = ref:selection()
			caret = { key = focus.key, a = a, b = b }
		end
		table.insert(drafts, { id = ctx.id, token = first.token, session = first.session, edits = edits,
			comment = comment:peek(), offset = offset:peek(), sending = sending:peek(), caret = caret })
		if #drafts > 64 then table.remove(drafts, 1) end
	end
	local function pending()
		if sending:get() then return true end
		for _, id in pairs(ctx.voice) do if Voice.pending(id) then return true end end
		return false
	end
	owner.pending = pending
	local function problem()
		if not attempted:get() then return nil end
		for key, field in pairs(ctx.fields) do
			if field.caption then
				local _, issue = parse(field, ctx.values[key]:get())
				if issue then return field.caption .. " · " .. issue end
			end
		end
		return nil
	end
	local function send(node)
		if ctx.locked or pending() or not node.control or not current(desktop:peek()) then return end
		if owner ~= pinned and (not owner.row or owner.row:peek().id ~= first.id) then return end
		local values = {}
		if not node.close then
			attempted:set(true)
			if problem() then return end
			for key, value in pairs(ctx.values) do
				local v, field = value:peek(), ctx.fields[key]
				if field.mode == "number" then v = parse(field, v) end
				-- An explicit clear must also remove an earlier server value.
				if v == nil and field.value ~= nil then v = ui.null end
				values[key] = v
			end
		end
		sending:set(true)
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
		if node.kind == "item" and node.control and not ctx.locked then
			return item(node, ctx.render, function() send(node) end)
		end
		local body = content(node, ctx)
		if not node.control or node.kind == "button" or node.kind == "chip" or node.kind == "item" then return body end
		local label = if node.kind == "error" then "Retry" elseif node.kind == "input" then "Send" else "Apply"
		return ui.column { w_full = true, gap = "$space.1", body,
			ui.row { ctx.action(node, label, "secondary") } }
	end
	local contentRows = if root.kind == "card" then table.clone(root.children) else { root }
	local subtitle = if first.html then "Static HTML" else nil
	if contentRows[1] and contentRows[1].kind == "text" and contentRows[1].style == "caption"
		and #contentRows[1].text <= 156 then subtitle = table.remove(contentRows, 1).text end
	local actions = {}
	local tail = contentRows[#contentRows]
	if tail and tail.kind == "stack" and tail.axis == "horizontal" and not tail.control
		and #tail.children == 2 then
		local a, b = tail.children[1], tail.children[2]
		if a.kind == "button" and b.kind == "button" and a.review and b.review and a.review ~= b.review then
			actions = table.remove(contentRows).children
		end
	end
	if #actions == 0 then
		while #contentRows > 0 and contentRows[#contentRows].kind == "button" do
			table.insert(actions, 1, table.remove(contentRows))
		end
	end
	local note, approve, changes
	for _, action in ipairs(actions) do
		if action.review == "approve" then approve = action elseif action.review == "changes" then changes = action end
	end
	if #actions == 2 and approve and changes then
		actions = { changes, approve }
		local last = contentRows[#contentRows]
		if last and last.kind == "input" and last.bind == "note" and ctx.values.note and not last.control
			and not last.required and (not last.value or last.value == "") and last.mode ~= "number" then
			note = table.remove(contentRows)
		end
	end
	if not note and comment:peek() then comment:set(false) end
	local function footer()
		local buttons = {}
		for _, action in ipairs(actions) do
			local revise = note and action == changes
			table.insert(buttons, ctx.action(action, nil, if revise then "ghost" elseif action == approve and action.variant ~= "danger" then "primary" else nil,
				if revise then function() comment:set(true) end else nil))
		end
		local source = if first.passive then "Read only" elseif card.disabled then card.notice
			elseif card.forwarded then "Reply to agent" elseif approve and changes then "Review" else "Reply to Jcode"
		return ui.column { gap = "$space.2", w_full = true, line(),
			ui.show(function() return not comment:get() and not sent:get() end, function()
				return ui.row {
					w_full = true, items = "center", justify = "end", gap = "$space.2", flex_wrap = true,
					words(source, "caption", "dim"), ui.div { grow = 1 }, buttons,
				}
			end),
			ui.show(comment, function()
				return ui.column { w_full = true, gap = "$space.2", ctx.render(note),
					ui.row { w_full = true, items = "center", justify = "end", flex_wrap = true, gap = "$space.2",
						ui.div { grow = 1 }, button("Cancel", "ghost", function()
							require("@app/screens/chat/feedback_media").discard(ctx.token, "report", ctx.id .. "/note")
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
	function owner.panel(mode, folded)
		local big, side = mode == "expanded", mode == "dock"
		-- Rust rotates the card ID for delivered and ambiguous actions.
		-- A rejected command may leave the same controls available.
		ui.effect(function()
			local s = desktop:get()
			if sending:peek() and (s.j.error or (s.notice and s.notice ~= "")) then sending:set(false) end
		end)
		local body = {}
		for i, node in ipairs(contentRows) do body[i] = ctx.render(node) end
		return ui.column {
			id = if side then "pinned-surface" elseif big then "expanded-surface" else nil,
			w_full = true, min_h = 0, h_full = side, max_w = if big or side then nil else 620,
			p = if side then "$space.1" else "$space.4", gap = "$space.3",
			bg = if side then nil elseif big then "$zeron.dialog.solid" else "$zeron.secondary.bg",
			rounded = "$radius.xl", border = if side then 0 else 1, border_color = "$border",
			ui.row {
				w_full = true, gap = "$space.2", items = "center", shrink = 0,
				ui.div { w = 32, h = 32, shrink = 0, items = "center", justify = "center", rounded = "$radius.md", bg = "$zeron.tone.accent.wash",
					ds.Icon { name = "document", size = 17, color = "$accent" } },
				ui.column { grow = 1, min_w = 0, gap = "$space.1", words(title, "heading"),
					if subtitle then words(subtitle, "caption", "dim") elseif card.forwarded then words("Agent reply", "caption", "dim") else nil },
				if not side and not big and not ctx.locked then ds.IconButton {
					icon = "pin", label = "Pin report", tooltip = "Pin above the draft", tone = "quiet", size = "sm",
					disabled = pending, on_click = function()
						if not pending() and current(desktop:peek()) then dock(owner) end
					end,
				} else nil,
				if folded then ds.IconButton { id = "fold-report", icon = "alt-arrow-down", label = "Collapse pinned report",
					size = "sm", tone = "quiet", disabled = pending, on_click = function()
						if not pending() then owner.remember() folded:set(true) end
					end } else nil,
				ds.IconButton { icon = if big or side then "close" else "expand-arrows",
					label = if side then "Return report to chat" elseif big then "Close report" else "Expand report",
					tooltip = if side then "Return to chat  ⌘." else nil, tone = "quiet", size = "sm",
					disabled = if big or side then nil else pending,
					on_click = function() if side then dock(nil) else owner.expanded:set(not big) end end },
			},
			if #body > 0 then ui.scroll { w_full = true, min_h = 0,
				id = if not big then "surface-body-" .. card.id else nil,
				offset = if big or side then ui.use_state(offset:peek()) else offset,
				grow = if side then 1 else nil, basis = if side then 0 else nil, max_h = if side then nil elseif big then 470 else 310,
				ui.column { w_full = true, gap = "$space.2", body } } else nil,
			ui.show(problem, function() return words(function() return problem() or "" end, "caption", "danger") end),
			if #actions > 0 then footer() elseif card.notice then words(card.notice, "caption", "dim") else nil,
		}
	end
	return owner
end

function M.render(block)
	local first = block:peek()
	if not first.passive then refresh_pin(first.id) end
	local owner = if pinned and pinned.first.id == first.id and not first.passive
		and pinned.first.session == first.session and pinned.first.card.revision == first.card.revision
		then pinned else report(first)
	owner.row = block
	ui.on_cleanup(function()
		if owner.row ~= block then return end
		owner.row = nil
		if owner ~= pinned then owner.remember() end
	end)
	local wanted = ui.shared("astra.show.card","")
	ui.effect(function()
		if first.html or first.passive then return end
		local key = wanted:get()
		local pin = key == "pin:" .. first.id
		if not pin and key ~= first.id then return end
		wanted:set("")
		local s = desktop:peek()
		if s.token ~= first.token or not s.ade or not s.ade.granted or owner == pinned then return end
		if pin then
			if s.ade.access == "full" and owner.current(s) and not owner.pending() then dock(owner) end
		else owner.expanded:set(true) end
	end)
	return ui.column { w_full = true,
		ui.show(function() return selected:get() == first.id and not first.passive end, function()
			return ui.button { id = "surface-back", label = "Show report in chat", on_click = function() dock(nil) end,
				w_full = true, min_w = 0, items = "center", gap = "$space.2", p = "$space.3", cursor = "pointer",
				rounded = "$radius.lg", bg = "$zeron.secondary.bg", hover = { bg = "$hover" },
				ds.Icon { name = "pin", size = 14, color = "$accent" },
				ui.text { owner.title, literal = true, grow = 1, min_w = 0, truncate = true, text_size = "$font.size.sm" },
				ds.Icon { name = "alt-arrow-right", size = 13, color = "$text.secondary" } }
		end, function() return owner.panel("inline") end),
		ui.modal { open = owner.expanded, label = owner.title, w = 820, p = 0,
			rounded = "$zeron.dialog.radius", bg = "$zeron.dialog.solid",
			build = function() return owner.panel("expanded") end } }
end

return M
