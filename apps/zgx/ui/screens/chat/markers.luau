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

local function projected(s)
	return mode.rows(s.j, s.bookmark_key)
end

local function current()
	local s = desktop:get()
	local page = route.current:get()
	local session = store.session:get()
	if page.name ~= "session" or not s.j or not s.j.online or not s.j.session_id
		or not session or page.session ~= s.j.session_id or session.id ~= page.session
		or shared.shown:get() ~= s.bookmark_key then return nil end
	return s
end

local function key(s, id)
	local scoped = if string.sub(id, 1, 6) == "local:" then s.token else s.bookmark_key
	return tostring(#scoped) .. "/" .. scoped .. "/" .. id
end

local function bookmarks(id)
	return if string.sub(id, 1, 6) == "local:" then temporary else saved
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
	if not row or not raw or raw.id ~= row.id or (expected and row.id ~= expected) then return end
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
end

local function marked(s, rows, before)
	for i = before - 1, 1, -1 do
		local id = rows[i].id
		if bookmarks(id):peek()[key(s, id)] then return i end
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
local function earlier(instance, s, rows, bookmark, remaining)
	if not s.j.earlier or not rows[1] or not s.j.rows[1] or remaining <= 0
		or (bookmark and not off_page(s)) then return end
	local request = {
		token = s.token, scope = s.bookmark_key, clean = mode.enabled(s.j, s.bookmark_key),
		head = rows[1].id, source = s.j.rows[1].id,
		bookmark = bookmark, remaining = remaining - 1, error = s.j.error,
	}
	instance.pending = request
	ui.after(15000, function()
		if instance.pending == request then instance.pending = nil end
	end)
	ui.invoke("astra", { token = s.token, op = "command", arg = { kind = "earlier" } })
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
	if request.keep_position then return end
	for i, row in ipairs(rows) do
		if row.id ~= request.head then continue end
		local target = if request.bookmark then marked(s, rows, i) else i - 1
		if target and target > 0 then
			go(s, target, rows[target].id)
		elseif request.bookmark then
			earlier(instance, s, rows, true, request.remaining)
		end
		return
	end
end

local function move(by, bookmark)
	local s = current()
	if not s or not active or active.which() ~= s.j.session_id then return end
	local rows = store.messages:peek()
	local index = locate(s, rows) or (if by < 0 then #rows + 1 else 0)
	local target = if bookmark then marked(s, rows, index) else index + by
	if target and rows[target] then
		active.pending = nil
		go(s, target, rows[target].id)
	elseif by < 0 and not active.pending then
		-- Bound one bookmark search even for stale or hidden IDs.
		earlier(active, s, rows, bookmark, if bookmark then 8 else 1)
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
			toggle_bookmark(s, index)
		end }
end

local function preview(text)
	local cut = utf8.offset(text, 181)
	return if cut then string.sub(text, 1, cut - 1) .. "…" else text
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
		earlier(instance, now, store.messages:peek(), false, 1)
		if instance.pending then instance.pending.keep_position = true end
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
			local id = key(s, row.id)
			local item = raw[i]
			local answer = item and item.id == row.id and (item.detail or {}).ask
			if row.role == "user" or answer or bookmarks(row.id):get()[id] then
				table.insert(result, { id = row.id, key = id, index = i, ordinal = #result + 1, user = row.role == "user" })
			end
		end
		return result
	end)
	local current_mark = ui.computed(function()
		local items = marks:get()
		local anchor = shared.anchor:get()
		local pos = if anchor then store.messages:index_of("id", anchor.id) else nil
		local picked = selected:get()
		local at = if pos then 1 else #items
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
	local function scroll(e)
		if not e.alt or not e.dy or e.dy == 0 then return false end
		local s, items = current(), marks:peek()
		if not s or active ~= instance or #items == 0 then return false end
		local next_mark = items[math.clamp(current_mark:peek() + math.sign(e.dy), 1, #items)]
		go(s, next_mark.index, next_mark.id)
		return true
	end
	return ui.scroll {
		id = "conversation-markers", offset = offset, label = "User message rail",
		absolute = true, right = 7, w = 23, h = height, on_wheel = scroll,
		top = function() return math.max(0, (space() - height()) / 2) end,
		ui.each(marks, function(mark)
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
				tooltip = HoverCard.Tip { max_w = 340, px = "$space.3", py = "$space.2", gap = "$space.1",
					ds.Text { function() return "Message " .. mark.ordinal .. " of " .. #marks:get() end,
						style = "caption", weight = "$font.weight.medium" },
					ds.Text { max_w = 340, wrap = true, function()
					local s = current()
					if not s or key(s, mark.id) ~= mark.key then return "" end
					local rows = store.messages:get()
					local row = rows[mark.index]
					if not row or row.id ~= mark.id then return "" end
					if not mark.user then return preview(row.text) end
					local first, second = "", ""
					local start = mark.index
					while start > 1 and rows[start].role ~= "user" do start -= 1 end
					if rows[start].role == "user" then second = preview(rows[start].text) end
					for i = start, #rows do
						if i > start and rows[i].role == "user" then break end
						local raw = source:get()[i]
						if raw and raw.id == rows[i].id and string.lower(raw.role) == "assistant" and rows[i].text ~= "" then
							first = preview(rows[i].text)
							if i == mark.index or mark.user then break end
						end
					end
					return first .. (if first ~= "" and second ~= "" then "\n" else "") .. second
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
		end, { key = function(mark) return mark.key .. "/" .. mark.index .. "/" .. mark.ordinal end }),
		ui.show(function() return #marks:get() > 1 end, function()
			return ui.button {
				id = "rail-end", w = 23, h = 14, shrink = 0, bg = "#00000000", hover = { bg = "#00000000" },
				px = ui.raw(2, "align with the message ticks"), py = 0, items = "center", justify = "end",
				label = "Jump to end", tooltip = "Jump to end", cursor = "pointer",
				on_click = function()
					local el = list:peek()
					if not current() or active ~= instance or not el then return end
					instance.pending = nil
					selected:set("")
					el:scroll_to_row(store.messages:len(), { align = "end" })
				end,
				ui.div { w = 8, h = 3, rounded = "$radius.sm", bg = "$accent" },
			}
		end),
	}
end

return M
