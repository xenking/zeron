-- Use Zeron's mention picker and its attached Files adapter. A Jcode prompt
-- carries a literal @path, not a shortened chip with a Zeron-only link.
local api = require("@app/screens/files/api")
local Atoms = require("@ds/composer_atoms")
local Tokens = require("@ds/mention_tokens")

local function target(s)
	local j, w = s.j, s.workspace
	if not api.jcode or not j or not j.online or j.read_only or s.managed or s.recording or j.transcribing
		or not s.token or not s.draft or s.draft.uncertain or not w or not w.can_browse
		or not w.session or w.session == "" or j.session_id ~= w.session or not w.cwd or w.cwd == "" then return nil end
	return { device = s.token, chat = w.session, root = w.cwd, generation = j.generation }
end

local function same(a, b)
	return a and b and a.device == b.device and a.chat == b.chat and a.root == b.root and a.generation == b.generation
end

return function(c, shared)
	local files = {}
	local results = ui.use_state(nil)
	local pending

	local function token()
		local el = Atoms.editor(shared.atoms)
		if not el then return nil end
		local _, caret = el:selection_bytes()
		if not caret then return nil end
		local text = c.text:peek()
		local t = Tokens.token(text, caret)
		if t and t.trigger == "@" and not Atoms.touches_atom(text, Atoms.live(shared.atoms, el), t.from, t.to) then
			return t
		end
	end

	local function current(request)
		if not same(request, target(c.state:peek())) then return false end
		local t = token()
		return t and t.query == request.query
	end

	local function search(request)
		if pending ~= request or not current(request) then
			if pending == request then pending = nil end
			return
		end
		local function finish(found)
			if pending ~= request then return end
			pending = nil
			if not current(request) then return end
			local items = {}
			for _, f in ipairs(found or {}) do
				local path = f.path
				if type(path) ~= "string" or path == "" or string.find(path, "%c") then continue end
				local folder, name = string.match(path, "^(.*)/([^/]+)$")
				table.insert(items, {
					value = path, label = name or path, detail = folder, file = true, dir = f.dir,
					consume = true, owner = request.device, target = request,
				})
			end
			results:set({ request = request, items = items })
		end
		api.search(request, request.query):after(finish, function() finish({}) end)
	end

	function files.available() return target(c.state:get()) ~= nil end

	local function schedule(request)
		if not same(request, target(c.state:peek())) then return end
		local t = token()
		if not t then return end
		local known = results:peek()
		if known and same(known.request, request) and known.request.query == t.query then return end
		if pending and same(pending, request) and pending.query == t.query then return end
		request.query = t.query
		pending = request
		ui.after(120, function() search(request) end)
	end

	function files.enabled()
		local request = target(c.state:get())
		if not request then return false end
		-- Native typing publishes text before updating the editor selection.
		-- Keep Enter bound to the picker immediately, sample the caret after it settles.
		ui.after(0, function() schedule(request) end)
		return true
	end

	function files.combine(base)
		return ui.computed(function()
			local data = table.clone(base:get() or {})
			local found = results:get()
			c.text:get()
			c.state:get()
			if found and current(found.request) then data["@"] = found.items end
			return data
		end)
	end

	function files.start()
		local request = target(c.state:peek())
		if not request then return end
		-- Return focus after the attachment menu has closed.
		ui.after(0, function()
			if not same(request, target(c.state:peek())) then return end
			local el = Atoms.editor(shared.atoms)
			if not el then return end
			el:focus()
			if token() then return end
			local text = c.text:peek()
			local _, caret = el:selection_bytes()
			local at = Atoms.snap_byte(text, Atoms.live(shared.atoms, el), caret or #text)
			local prefix = if at > 0 and not text:sub(at, at):match("[%s%(%[{>]") then " @" else "@"
			local suffix = if at < #text and not text:sub(at + 1, at + 1):match("%s") then " " else ""
			el:set_selection_bytes(at, at)
			el:replace_selection(prefix .. suffix)
			el:set_selection_bytes(at + #prefix, at + #prefix)
		end)
	end

	-- The native picker consumed exactly the @query. Preserve adjacent text,
	-- editor undo history, UTF-8 boundaries and the other attachment atoms.
	function files.choose(item)
		if not same(item.target, target(c.state:peek())) then return end
		local el = Atoms.editor(shared.atoms)
		if not el then return end
		local _, at = el:selection_bytes()
		if not at then return end
		local path = "@" .. item.value
		local space = c.text:peek():sub(at + 1, at + 1) == " "
		el:replace_selection(path .. (if item.dir then "/" elseif space then "" else " "))
		if space and not item.dir then el:set_selection_bytes(at + #path + 1, at + #path + 1) end
	end

	return files
end
