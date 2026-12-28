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

local function move(by)
	local s = current()
	if not s then return end
	local rows = store.messages:peek()
	local index = locate(s, rows) or (if by < 0 then #rows + 1 else 0)
	go(s, index + by)
end

function M.install()
	ui.command { id = "jcode.previous", title = "Previous message", menu = "View",
		key = "cmd+alt+arrowup", run = function() move(-1) end }
	ui.command { id = "jcode.next", title = "Next message", menu = "View",
		key = "cmd+alt+arrowdown", run = function() move(1) end }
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

function M.rail(which, list, foot)
	local rail = ui.ref()
	local offset = ui.state("chat.jcode.marker_offset", 0)
	local instance = { which = which, list = list, rail = rail, offset = offset }
	ui.on_mount(function() active = instance end)
	ui.on_cleanup(function() if active == instance then active = nil end end)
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
					local other = rows[mark.index + (if mark.user then 1 else -1)]
					local answer = if mark.user then other else row
					local prompt = if mark.user then row else other
					local first = if answer and answer.role == "assistant" then preview(answer.text) else ""
					local second = if prompt and prompt.role == "user" then preview(prompt.text) else ""
					return first .. (if first ~= "" and second ~= "" then "\n" else "") .. second
				end },
				on_click = function()
					local s = current()
					if s and key(s, mark.id) == mark.key then go(s, mark.index, mark.id) end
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
