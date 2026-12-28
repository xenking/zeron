-- Keep only scoped row identifiers in preferences. Preview text is read from
-- the selected live transcript at hover time.
local ds = require("@ds")
local route = require("@app/screens/shell/route")
local store = require("@app/screens/chat/store")
local shared = require("@app/screens/chat/shared")
local desktop = ui.shared("astra", {})
local saved = ui.persist("chat.jcode.bookmarks", {})
local temporary = ui.shared("chat.jcode.temporary_marks", {})
local selected = ui.shared("chat.jcode.selected_mark", "")
local active
local M = {}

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

local function go(s, index, expected)
	if not active or active.which() ~= s.j.session_id then return end
	local row = store.messages:peek()[index]
	local original = s.j.rows[index]
	local list = active.list:peek()
	if not list or not row or not original or row.id ~= original.id or (expected and row.id ~= expected) then return end
	selected:set(key(s, row.id))
	list:scroll_to_row(index, { align = "center" })
	local height = active.rail.height or 0
	if height > 0 then active.offset:set(math.max(0, (index - 0.5) * 14 - height / 2)) end
end

local function marked(s, rows, before)
	for i = before - 1, 1, -1 do
		local id = rows[i].id
		if bookmarks(id):peek()[key(s, id)] then return i end
	end
	return nil
end

local function off_page(s, rows)
	local prefix = key(s, "")
	local loaded = {}
	for _, row in ipairs(rows) do loaded[key(s, row.id)] = true end
	for id in pairs(saved:peek()) do
		if string.sub(id, 1, #prefix) == prefix and not loaded[id] then return true end
	end
	return false
end

-- Only a user navigation command starts a fetch. A changing live tail is not
-- proof that history arrived. Wait for the old first ID to move down the list.
local function earlier(instance, s, rows, bookmark, remaining)
	if not s.j.earlier or not rows[1] or not s.j.rows[1] or rows[1].id ~= s.j.rows[1].id
		or remaining <= 0 or (bookmark and not off_page(s, rows)) then return end
	local request = {
		token = s.token, scope = s.bookmark_key, clean = s.j.clean, head = rows[1].id,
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
		or s.j.clean ~= request.clean or instance.which() ~= s.j.session_id
		or (s.j.error and s.j.error ~= request.error) then
		instance.pending = nil
		return
	end
	local rows = store.messages:peek()
	if #s.j.rows ~= #rows or not rows[1] or not s.j.rows[1] or s.j.rows[1].id ~= rows[1].id then return end
	if rows[1].id == request.head and s.j.earlier then return end
	instance.pending = nil
	if request.keep_position then return end
	for i, row in ipairs(rows) do
		if row.id ~= request.head then continue end
		if i < 2 then return end
		local target = if request.bookmark then marked(s, rows, i) else i - 1
		if target then
			go(s, target, rows[target].id)
		else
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
			local row = rows[index]
			if not row or not s.j.rows[index] or row.id ~= s.j.rows[index].id then return end
			local marks, id = bookmarks(row.id), key(s, row.id)
			local next_marks = table.clone(marks:peek())
			next_marks[id] = if next_marks[id] then nil else true
			marks:set(next_marks)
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
	local rail = ui.ref()
	local offset = ui.state("chat.jcode.marker_offset", 0)
	local instance = { which = which, list = list, rail = rail, offset = offset }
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
		if not s or s.token ~= request.token or s.bookmark_key ~= request.scope or s.j.clean ~= request.clean then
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
	local marks = ui.computed(function()
		local s = current()
		local result = {}
		if not s or which() ~= s.j.session_id then return result end
		for i, row in ipairs(store.messages:get()) do
			result[i] = { id = row.id, key = key(s, row.id), index = i, user = row.role == "user" }
		end
		return result
	end)
	return ui.scroll {
		id = "conversation-markers", ref = rail, offset = offset,
		absolute = true, top = 22, right = 11, w = 18,
		bottom = function() return math.max(20, foot() + 14) end,
		ui.each(marks, function(mark)
			local function pinned() return bookmarks(mark.id):get()[mark.key] == true end
			return ui.button {
				w = 18, h = 14, px = 1, py = 0, items = "center", justify = "end", cursor = "pointer",
				label = function() return (if pinned() then "Bookmarked message " else "Message ") .. mark.index end,
				tooltip = ds.Text { max_w = 340, wrap = true, function()
					local s = current()
					if not s or key(s, mark.id) ~= mark.key then return "" end
					local rows = store.messages:get()
					local row = rows[mark.index]
					if not row or row.id ~= mark.id then return "" end
					local first, second = "", ""
					local start = mark.index
					while start > 1 and rows[start].role ~= "user" do start -= 1 end
					if rows[start].role == "user" then second = preview(rows[start].text) end
					for i = start, #rows do
						if i > start and rows[i].role == "user" then break end
						local raw = s.j.rows[i]
						if raw and raw.id == rows[i].id and string.lower(raw.role) == "assistant" and rows[i].text ~= "" then
							first = preview(rows[i].text)
							if i == mark.index or mark.user then break end
						end
					end
					return first .. (if first ~= "" and second ~= "" then "\n" else "") .. second
				end },
				on_click = function()
					local s = current()
					if s and active == instance and key(s, mark.id) == mark.key then
						instance.pending = nil
						go(s, mark.index, mark.id)
					end
				end,
				ui.div { w = if mark.user then 14 else 8, h = 3, rounded = 2, bg = function()
					if pinned() then return "$accent" end
					return if selected:get() == mark.key then "$text.secondary" else "$border.strong"
				end },
			}
		end, { key = function(mark) return mark.key .. "/" .. mark.index end }),
	}
end

return M
