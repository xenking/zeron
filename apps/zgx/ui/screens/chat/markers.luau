-- Keep only scoped row identifiers in preferences. Preview text is read from
-- the selected live transcript at hover time.
local ds = require("@ds")
local HoverCard = require("@ds/hover_card")
local route = require("@app/screens/shell/route")
local store = require("@app/screens/chat/store")
local shared = require("@app/screens/chat/shared")
local mode = require("@app/screens/chat/display_mode")
local desktop = ui.shared("astra", {})
local saved = ui.persist("chat.jcode.bookmarks", {})
local temporary = ui.shared("chat.jcode.temporary_marks", {})
local selected = ui.shared("chat.jcode.selected_mark", "")
local active
local M = { display_mode = mode.buttons }
local rail_visible = ui.persist("chat.jcode.user_rail", true)
M.rail_visible = rail_visible
M.viewport = ui.state("chat.jcode.viewport", 0)

-- /cls is a local view boundary. Do not edit the server snapshot, retain
-- message bodies, or carry the boundary into a new connection.
local cleared = ui.shared("chat.jcode.cleared_views", {})
function M.view(j, owner, scope)
	local cut = cleared:get()[owner]
	if not cut or cut.scope ~= scope then return j end
	local view = table.clone(j)
	view.rows, view.surfaces, view.earlier = {}, {}, false
	local rows, start = j.rows or {}, 1
	for i = #rows, 1, -1 do
		if cut.rows[rows[i].id] then start = i + 1 break end
	end
	for i = start, #rows do table.insert(view.rows, rows[i]) end
	for _, card in ipairs(j.surfaces or {}) do
		if not cut.cards[card.id] then table.insert(view.surfaces, card) end
	end
	return view
end

-- Earlier messages first restores the page that is already in memory.
function M.restore_view(s)
	local cut = cleared:peek()[s.token]
	if not cut or cut.scope ~= s.bookmark_key then return false end
	cleared:set_key({s.token}, nil)
	return true
end

local function projected(s)
	local raw = mode.rows(s.j, s.bookmark_key)
	if #(s.j.surfaces or {}) == 0 and #raw == #store.messages:get() then return raw end
	local byId, aligned = {}, {}
	for _, row in ipairs(raw) do byId[row.id] = row end
	for i, row in ipairs(store.messages:get()) do
		aligned[i] = byId[row.id] or {id=row.id, role="surface", detail={hidden=true}}
	end
	return aligned
end

local function current()
	local s = desktop:get()
	local page = route.current:get()
	local session = store.session:get()
	if page.name ~= "session" or not s.j or not s.j.online or not s.j.session_id
		or not session or page.session ~= s.j.session_id or session.id ~= page.session
		or shared.shown:get() ~= s.bookmark_key then return nil end
	local view = M.view(s.j, s.token, s.bookmark_key)
	if view ~= s.j then
		s = table.clone(s)
		s.j = view
	end
	return s
end

local function key(s, id)
	-- Live assistant text carries stream:<message_id>. History keeps only the
	-- original ID. Preserve two distinct rows if both are already present.
	local original = string.match(id, "^stream:(.+)$")
	if original and not store.messages:index_of("id", original) then id = original end
	local scoped = if string.sub(id, 1, 6) == "local:" then s.token else s.bookmark_key
	return tostring(#scoped) .. "/" .. scoped .. "/" .. id
end

local function bookmarks(id)
	return if string.sub(id, 1, 6) == "local:" then temporary else saved
end

function M.clear_view(s)
	if not s.token or not s.bookmark_key or not s.j.session_id then return end
	local cut = { scope = s.bookmark_key, rows = {}, cards = {} }
	for _, row in ipairs(s.j.rows or {}) do
		cut.rows[row.id] = true
		local original = string.match(row.id, "^stream:(.+)$")
		if original then cut.rows[original] = true end
	end
	for _, card in ipairs(s.j.surfaces or {}) do cut.cards[card.id] = true end
	local function forget(marks, scope)
		local prefix = tostring(#scope) .. "/" .. scope .. "/"
		local keep = {}
		for id, value in pairs(marks:peek()) do
			if string.sub(id, 1, #prefix) ~= prefix then keep[id] = value end
		end
		marks:set(keep)
	end
	ui.batch(function()
		forget(saved, s.bookmark_key)
		forget(temporary, s.token)
		if active and active.which() == s.j.session_id then active.pending = nil end
		selected:set("")
		shared.anchor:set(nil)
		shared.offset:set(require("@ds/transcript").PAST_END)
		cleared:set_key({s.token}, cut)
	end)
end

local function private(item)
	local detail = item.detail or {}
	return item.work or detail.hidden or detail.memory or item.role == "memory" or string.sub(item.role, 1, 7) == "Memory "
		or string.lower(detail.name or (detail.tool or {}).name or "") == "memory"
end

-- A settled decision starts a turn just like a user prompt. An outstanding
-- request stays on its question card, and tool output is never a prompt.
local function turn(row, item)
	local detail = item.detail or {}
	local tool = detail.tool or {}
	return row.role == "user" or ((detail.ask or tool.ask) and detail.complete ~= false
		and not detail.failed and not detail.error and not tool.is_error)
end

local function locate(s, rows)
	local picked = selected:peek()
	local anchor = shared.anchor:peek()
	local fallback
	for i, row in ipairs(rows) do
		if key(s, row.id) == picked then return i end
		if anchor and row.id == anchor.id then fallback = i end
	end
	return fallback
end

local function toggle_bookmark(s, index, expected)
	local row = store.messages:peek()[index]
	local raw = projected(s)[index]
	if not row or not raw or raw.id ~= row.id or private(raw) or (expected and row.id ~= expected) then return end
	local marks, id = bookmarks(row.id), key(s, row.id)
	local next_marks = table.clone(marks:peek())
	next_marks[id] = if next_marks[id] then nil else true
	marks:set(next_marks)
end

local function go(s, index, expected)
	if not active or active.which() ~= s.j.session_id then return end
	local row = store.messages:peek()[index]
	local original = projected(s)[index]
	local list = active.list:peek()
	if not list or not row or not original or row.id ~= original.id or (expected and row.id ~= expected) then return end
	selected:set(key(s, row.id))
	list:scroll_to_row(index, { align = "start" })
	M.viewport:set(M.viewport:peek() + 1)
end

local function previous(s, rows, before, include_turns)
	local raw = projected(s)
	for i = before - 1, 1, -1 do
		local id = rows[i].id
		if raw[i] and raw[i].id == id and not private(raw[i]) and
			((include_turns and turn(rows[i], raw[i])) or bookmarks(id):peek()[key(s, id)]) then return i end
	end
	return nil
end

local function off_page(s)
	local prefix = key(s, "")
	local loaded = {}
	for _, row in ipairs(s.j.rows) do loaded[key(s, row.id)] = true end
	for id in pairs(saved:peek()) do
		if string.sub(id, 1, #prefix) == prefix and not loaded[id] then return true end
	end
	return false
end

-- Only a user navigation command starts a fetch. A changing live tail is not
-- proof that history arrived. Wait for the old first ID to move down the list.
local function earlier(instance, s, rows, kind, remaining)
	if not s.j.earlier or not rows[1] or not s.j.rows[1] or remaining <= 0
		or (kind == "bookmark" and not off_page(s)) then return end
	local request = {
		token = s.token, scope = s.bookmark_key, clean = mode.enabled(s.j, s.bookmark_key),
		head = rows[1].id, source = s.j.rows[1].id,
		kind = kind, remaining = remaining - 1, error = s.j.error,
	}
	instance.pending = request
	ui.after(15000, function()
		if instance.pending == request then instance.pending = nil end
	end)
	ui.invoke("astra", { token = s.token, op = "command", arg = { kind = "earlier" } })
end

-- A trace link is a row identity, never a search by text or ordinal.
function M.present_card(token, card, pin)
	local s = current()
	if not s or s.token ~= token or not active or active.which() ~= s.j.session_id then return false end
	local key = token .. "/surface/" .. card
	local i = store.messages:index_of("id",key)
	local list = active.list:peek()
	if not i or not list then return false end
	list:scroll_to_row(i,{align="start"})
	M.viewport:set(M.viewport:peek() + 1)
	ui.shared("astra.show.card",""):set(if pin then "pin:" .. key else key)
	return true
end

function M.reveal(token, jump, remaining)
	local s = current()
	if not s or s.token ~= token or not active or active.which() ~= s.j.session_id then return end
	if jump.row and mode.rows(s.j, s.bookmark_key, jump.row) then
		ui.after(0, function() M.reveal(token, jump, remaining) end)
		return true
	end
	local rows = store.messages:peek()
	for i, item in ipairs(projected(s)) do
		if item.id == jump.row and rows[i] and rows[i].id == jump.row and not private(item) then
			active.pending = nil
			if jump.kind == "result" or jump.kind == "turn_diff" then
				require("@app/screens/chat/tool_result").reveal(token, jump.row, jump.kind)
			end
			go(s,i,jump.row)
			return true
		end
	end
	for _, raw in ipairs(s.j.rows) do if raw.id == jump.row then return end end
	if jump.kind == "message" and not active.pending then
		earlier(active,s,rows,"trace",remaining or 8)
		if active.pending then active.pending.jump = jump end
	end
end

local function resume(instance)
	local request = instance.pending
	if not request then return end
	local s = current()
	if active ~= instance or not s or s.token ~= request.token or s.bookmark_key ~= request.scope
		or mode.enabled(s.j, s.bookmark_key) ~= request.clean or instance.which() ~= s.j.session_id
		or (s.j.error and s.j.error ~= request.error) then
		instance.pending = nil
		return
	end
	local rows = store.messages:peek()
	local raw = projected(s)
	if #raw ~= #rows or not rows[1] or not raw[1] or raw[1].id ~= rows[1].id then return end
	if s.j.rows[1].id == request.source and s.j.earlier then return end
	instance.pending = nil
	if request.kind == "prefetch" then return end
	if request.kind == "trace" then M.reveal(s.token, request.jump, request.remaining) return end
	for i, row in ipairs(rows) do
		if row.id ~= request.head then continue end
		local target = if request.kind == "row" then i - 1 else previous(s, rows, i, request.kind == "turn")
		if target and target > 0 then
			go(s, target, rows[target].id)
		elseif request.kind ~= "row" then
			earlier(instance, s, rows, request.kind, request.remaining)
		end
		return
	end
end

local function move(by, bookmark)
	local s = current()
	if not s or not active or active.which() ~= s.j.session_id then return end
	local rows = store.messages:peek()
	local index = locate(s, rows) or (if by < 0 then #rows + 1 else 0)
	local target = if bookmark then previous(s, rows, index) else index + by
	if not bookmark then
		local raw = projected(s)
		while rows[target] and (rows[target].role == "wake" or (raw[target] and private(raw[target]))) do
			target += by
		end
	end
	if target and rows[target] then
		active.pending = nil
		go(s, target, rows[target].id)
	elseif by < 0 and not active.pending then
		-- Bound one bookmark search even for stale or hidden IDs.
		earlier(active, s, rows, if bookmark then "bookmark" else "row", if bookmark then 8 else 1)
	end
end

function M.install()
	ui.command { id = "clean", title = "Toggle Clean Chat", menu = "View",
		key = "cmd+ctrl+shift+j", run = mode.toggle }
	ui.command { id = "jcode.toggle_rail", title = "Toggle user message rail", menu = "View",
		run = function() rail_visible:set(not rail_visible:peek()) end }
	ui.command { id = "jcode.previous", title = "Previous message", menu = "View",
		key = "cmd+alt+arrowup", run = function() move(-1) end }
	ui.command { id = "jcode.next", title = "Next message", menu = "View",
		key = "cmd+alt+arrowdown", run = function() move(1) end }
	ui.command { id = "jcode.previous_bookmark", title = "Previous bookmarked message", menu = "View",
		key = "cmd+alt+shift+arrowup", run = function() move(-1, true) end }
	ui.command { id = "jcode.bookmark", title = "Toggle message bookmark", menu = "View",
		key = "cmd+alt+b", run = function()
			local s = current()
			if not s or not active or active.which() ~= s.j.session_id then return end
			local rows = store.messages:peek()
			local index = locate(s, rows) or #rows
			local raw = projected(s)
			while index > 0 and (rows[index].role == "wake" or (raw[index] and private(raw[index]))) do
				index -= 1
			end
			if index > 0 then toggle_bookmark(s, index) end
		end }
end

local function preview(text)
	local cut = utf8.offset(text, 181)
	local line = string.gsub(if cut then string.sub(text, 1, cut - 1) else text, "%s+", " ")
	return if cut then line .. "…" else line
end

local function turn_preview(mark, rows, raw)
	local start = mark.index
	local row, item = rows[start], raw[start]
	if not row or row.id ~= mark.id or not item or item.id ~= row.id or private(item) then return "" end
	-- An explicit bookmark on an assistant row keeps that reply together
	-- with its own prompt, even if a later response completed the turn.
	local stop = #rows
	if not turn(row, item) then
		if string.lower(item.role) ~= "assistant" then return preview(row.text) end
		stop = start
		repeat
			start -= 1
			row, item = rows[start], raw[start]
			if not row or not item or item.id ~= row.id then return preview(rows[stop].text) end
		until not private(item) and turn(row, item)
	end
	local prompt = row.text
	local detail = item.detail or {}
	local ask = detail.ask or (detail.tool or {}).ask
	if type(ask) == "table" then
		local first = (ask.questions or {})[1]
		prompt = if first and first.question then first.question else "Decision"
	elseif not string.find(prompt, "%S") and row.attachments and row.attachments[1] then
		prompt = row.attachments[1].name or "Image"
	end
	-- Prefer the final response, not a progress note before a tool call.
	local answer
	for i = start + 1, stop do
		local next_item = raw[i]
		if not next_item or next_item.id ~= rows[i].id then break end
		if private(next_item) then continue end
		if turn(rows[i], next_item) then break end
		local d = next_item.detail or {}
		if string.lower(next_item.role) == "assistant" and not d.tool and not d.command and not d.ask
			and string.find(rows[i].text, "%S") then
			answer = rows[i].text
		end
	end
	return (if answer then preview(answer) .. "\n" else "") .. preview(prompt)
end

-- Only a scroll gesture should prefetch. Layout changes, restored positions
-- and bookmark jumps also move the scroll offset.
function M.wheel(e)
	local instance = active
	local s = current()
	if instance and s and selected:peek() ~= "" then selected:set("") end
	if not instance or instance.pending or not s or not s.j.earlier or (e.dy or 0) >= 0 then return false end
	ui.after(0, function()
		if active ~= instance or instance.pending or shared.offset:peek() > 240 then return end
		local now = current()
		if not now or now.token ~= s.token or now.bookmark_key ~= s.bookmark_key then return end
		earlier(instance, now, store.messages:peek(), "prefetch", 1)
	end)
	return false
end

function M.rail(which, list, foot)
	local offset = ui.use_state(0)
	local instance = { which = which, list = list }
	ui.on_mount(function() active = instance end)
	ui.on_cleanup(function()
		instance.pending = nil
		if active == instance then active = nil end
	end)
	ui.effect(function()
		local s = current()
		store.messages:get()
		local request = instance.pending
		if not request then return end
		if not s or s.token ~= request.token or s.bookmark_key ~= request.scope
			or mode.enabled(s.j, s.bookmark_key) ~= request.clean then
			instance.pending = nil
		elseif not request.scheduled then
			-- Let Transcript reconcile its keyed rows before centering a new one.
			request.scheduled = true
			ui.after(0, function()
				request.scheduled = false
				if instance.pending == request then resume(instance) end
			end)
		end
	end)
	local source = ui.computed(function()
		local s = current()
		return if s then projected(s) else {}
	end)
	local marks = ui.computed(function()
		local s = current()
		local result = {}
		if not s or which() ~= s.j.session_id or not rail_visible:get() then return result end
		local raw = source:get()
		for i, row in ipairs(store.messages:get()) do
			local item = raw[i]
			if not item or item.id ~= row.id or private(item) then continue end
			local id = key(s, row.id)
			if turn(row, item) or bookmarks(row.id):get()[id] then
				table.insert(result, { id = row.id, key = id, index = i, ordinal = #result + 1 })
			end
		end
		return result
	end)
	local current_mark = ui.computed(function()
		local items = marks:get()
		local anchor = shared.anchor:get()
		local pos = if anchor then store.messages:index_of("id", anchor.id) else nil
		local picked = selected:get()
		local at = if pos then 1 elseif #items > 1 then #items + 1 else #items
		for i, mark in ipairs(items) do
			if mark.key == picked then return i end
			if pos and mark.index <= pos then at = i end
		end
		return at
	end)
	local function space()
		return math.max(0, (list.height or 0) - foot())
	end
	local function height()
		local count = #marks:get()
		return math.min((count + (if count > 1 then 1 else 0)) * 14, math.max(14, math.floor(space() * 0.35)))
	end
	ui.effect(function()
		local at, h = current_mark:get(), height()
		offset:set(math.max(0, (at - 0.5) * 14 - h / 2))
	end)
	local function latest()
		if not current() or active ~= instance or not list:peek() then return end
		instance.pending = nil
		selected:set("")
		require("@ds/transcript").latest()
	end
	local function scroll(e)
		if not e.alt or not e.dy or e.dy == 0 then return false end
		local s, items = current(), marks:peek()
		if not s or active ~= instance or #items == 0 then return false end
		local at = current_mark:peek()
		local index = at + math.sign(e.dy)
		local anchor = shared.anchor:peek()
		if e.dy < 0 and items[at] and selected:peek() ~= items[at].key
			and (not anchor or anchor.id ~= items[at].id or (anchor.dy or 0) < -1) then
			index = at
		end
		local mark = items[index]
		if mark then
			instance.pending = nil
			go(s, mark.index, mark.id)
		elseif index < 1 and not instance.pending then
			earlier(instance, s, store.messages:peek(), "turn", 8)
		elseif index > #items then
			latest()
		end
		return true
	end
	-- Mount only the ticks near the viewport. The parent still owns
	-- the offset, wheel gestures and the final jump-to-end button.
	local ticks = ui.list {
		virtualize = "ancestor", w_full = true, height = 14,
		data = marks, key = function(mark) return mark.key .. "/" .. mark.index .. "/" .. mark.ordinal end,
		row = function(mark)
			local function pinned() return bookmarks(mark.id):get()[mark.key] == true end
			local hover = ui.use_state(false)
			local function visit(bookmark)
				local s = current()
				if not s or active ~= instance or key(s, mark.id) ~= mark.key then return end
				if bookmark then toggle_bookmark(s, mark.index, mark.id) return end
				instance.pending = nil
				go(s, mark.index, mark.id)
			end
			return ui.button {
				w = 23, h = 14, shrink = 0, bg = "#00000000", hover = { bg = "#00000000" },
				px = ui.raw(2, "room for the highlighted tick"), py = 0, items = "center", justify = "end", cursor = "pointer",
				on_hover = function(inside) hover:set(inside) end,
				label = function() return (if pinned() then "Bookmarked message " else "Message ") .. mark.index end,
				tooltip_placement = { side = "left", align = "center", offset = 4 }, tooltip_delay = 100,
				tooltip = HoverCard.Tip { max_w = 340, px = "$space.3", py = "$space.2", gap = "$space.1",
					ds.Text { function() return "Message " .. mark.ordinal .. " of " .. #marks:get() end,
						style = "caption", weight = "$font.weight.medium" },
					ds.Text { max_w = 340, wrap = true, function()
						local s = current()
						if not s or key(s, mark.id) ~= mark.key then return "" end
						return turn_preview(mark, store.messages:get(), source:get())
					end },
					ds.Text { function()
						return "Click to jump · ⌘ click to " .. (if pinned() then "remove bookmark" else "bookmark")
					end, style = "caption", tone = "secondary" },
				},
				on_click = function(e) visit(e and (e.cmd or e.meta)) end,
				context_menu = function()
					return { ui.menu_item { label = if pinned() then "Remove bookmark" else "Bookmark message",
						on_click = function() visit(true) end } }
				end,
				ui.div { w = function()
					return if hover:get() then 19 elseif current_mark:get() == mark.ordinal then 17 else 12
				end, h = 3, rounded = "$radius.sm", bg = function()
					if hover:get() then return "$text.primary" end
					if pinned() then return "$accent" end
					return if current_mark:get() == mark.ordinal then "$text.secondary" else "$border.strong"
				end },
			}
		end,
	}
	return ui.scroll {
		id = "conversation-markers", offset = offset, label = "User message rail",
		absolute = true, right = 7, w = 23, h = height, on_wheel = scroll,
		top = function() return math.max(0, (space() - height()) / 2) end,
		ticks,
		ui.show(function() return #marks:get() > 1 end, function()
			return ui.button {
				id = "rail-end", w = 23, h = 14, shrink = 0, bg = "#00000000", hover = { bg = "#00000000" },
				px = ui.raw(2, "align with the message ticks"), py = 0, items = "center", justify = "end",
				label = "Jump to end", tooltip = "Jump to end", cursor = "pointer",
				on_click = latest,
				ui.div { w = function() return if current_mark:get() > #marks:get() then 16 else 8 end,
					h = 3, rounded = "$radius.sm", bg = "$accent" },
			}
		end),
	}
end

return M
