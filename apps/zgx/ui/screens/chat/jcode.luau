-- Adapter for the original chat store and composer. The desktop host owns
-- session identifiers, submitted drafts, staged files and acknowledgement.
local Quote = require("@ds/quote")
local Dropdown = require("@ds/dropdown")
local Button = require("@ds/button")
local Icon = require("@ds/icon")
local M = {}
local desktop = ui.shared("astra", {})
local panel = ui.shared("astra.panel", "")
local installed = false
local shared, store, route
local token, previous, submitting, auto_queue
M.text = ui.shared("chat.composer.text", "")
M.cwd = ui.shared("astra.cwd", "")
M.mode = ui.shared("astra.mode", "send")
M.skill = ui.shared("astra.skill", "")
M.pinned = ui.shared("astra.pinned", false)

local function fire(op, arg)
	local s = desktop:peek()
	if s.token == nil or s.token ~= token then return end
	ui.invoke("astra", { token = token, op = op, arg = arg or {} })
end

local function command(kind, arg)
	local data = arg or {}
	data.kind = kind
	fire("command", data)
end

function M.show(name)
	panel:set(name)
end

local function writable(s)
	return s.j and not s.managed and not s.j.read_only
end

local function editable(s)
	return writable(s) and s.draft and not s.draft.uncertain and s.token == token
end

local function set(state, value)
	if state:peek() ~= value then state:set(value) end
end

local function draft(s)
	local d = s.draft
	if not d then return end
	local changed = s.token ~= token
	if changed then
		previous, submitting, auto_queue = nil, nil, nil
		token = s.token
		shared.atoms:set({})
		shared.quotes:set({})
		shared.chosen:set({})
		shared.focus:add(1)
	end
	-- The standard composer clears its editor after on_send. Do not write
	-- that clear through to the durable draft until the server accepts it.
	if submitting and not d.uncertain then
		submitting = nil
		set(M.text, d.text or "")
	elseif not submitting and (not previous or previous.text ~= d.text) then
		set(M.text, d.text or "")
	end
	if not previous or previous.cwd ~= d.cwd then set(M.cwd, d.cwd or "") end
	if not auto_queue and (not previous or previous.mode ~= d.mode) then
		set(M.mode, if d.mode == "" then "send" else d.mode or "send")
	end
	if not previous or previous.skill ~= d.skill then set(M.skill, d.skill or "") end
	if not previous or previous.pinned ~= d.pinned then set(M.pinned, d.pinned == true) end
	local staged = {}
	for _, path in ipairs(d.files or {}) do
		table.insert(staged, { id = path, kind = "file", name = string.match(path, "[^/]+$") or path })
	end
	local old = shared.cargo:peek()
	local same = #old == #staged
	for i, item in ipairs(staged) do
		if not old[i] or old[i].id ~= item.id then same = false break end
	end
	if not same then shared.cargo:set(staged) end
	previous = d
	if auto_queue and not d.uncertain and not submitting then
		-- A running turn queues a normal Enter. Do not change the user's
		-- selected send mode for the next turn after this one was accepted.
		auto_queue = nil
		M.sync()
	end
end

local function words()
	local text = M.text:peek()
	local quotes = shared.quotes:peek()
	if next(quotes) then return Quote.expand(text, Quote.kept(text, quotes)) end
	return text
end

function M.sync(mode)
	if not previous or submitting or not editable(desktop:peek()) then return end
	fire("draft", { text = words(), cwd = M.cwd:peek(), mode = mode or M.mode:peek(),
		skill = M.skill:peek(), pinned = M.pinned:peek() })
end

local slash = {
	["/models"] = "Models", ["/context"] = "Context", ["/skills"] = "Skills",
	["/tools"] = "Tools", ["/queue"] = "Queue", ["/usage"] = "Usage",
	["/swarm"] = "Swarm", ["/routing"] = "Routing", ["/todos"] = "Todos",
	["/mode"] = "Mode", ["/results"] = "Results", ["/files"] = "Files", ["/git"] = "Git", ["/hosts"] = "Hosts",
}

function M.send()
	local s = desktop:peek()
	if submitting or not editable(s) or not s.j.online then return false end
	local text = words()
	local target = slash[string.match(text, "^%s*(/[%a]+)%s*$") or ""]
	if target then
		M.text:set("")
		M.sync()
		M.show(target)
		return false
	end
	local mode = M.mode:peek()
	if s.j.running and mode == "send" then
		mode = if table.find(s.j.capabilities or {}, "queued_prompt_fifo_v1") then "queue" else "after_yield"
		auto_queue = true
	end
	M.sync(mode)
	submitting = true
	fire("send", { text = text })
	return true
end

function M.scroll_key(id)
	local s = desktop:get()
	if not s.j or not s.j.online or id ~= s.j.session_id then return nil end
	return s.bookmark_key
end

local function transcript(s)
	local j = s.j
	local id = j.session_id
	local messages = {}
	local session = nil
	local live = { id = "", text = "" }
	if j.online and id then
		local title = id
		for _, item in ipairs(j.catalog or {}) do
			if item.id == id then title = item.title break end
		end
		session = {
			id = id, state = "ready", title = title, cwd = j.working_dir,
			harness = "jcode", running = j.running, model = j.model, model_label = j.model,
			effort = j.effort, context_tokens = j.prompt_tokens, context_window = j.budget,
		}
		for i, row in ipairs(j.rows or {}) do
			local role = string.lower(row.role)
			local mine = role == "user" or role == "human"
			local body = row.text
			if not mine and role ~= "assistant" then body = "**" .. row.role .. "**\n\n" .. body end
			local streaming = j.running and i == #j.rows and role == "assistant"
			if streaming then live = { id = row.id, text = body } end
			messages[i] = { id = row.id, role = if mine then "user" else "assistant", text = body,
				streaming = streaming, model = if streaming then j.model else nil }
		end
	end
	store.session:set(session)
	store.messages:set(messages)
	store.draft:set(live)
end

local function catalog(j)
	local models, seen = {}, {}
	for _, id in ipairs(j.models or {}) do
		if seen[id] then continue end
		seen[id] = true
		local item = { value = id, label = id, harness = "jcode" }
		if id == j.model and j.effort and j.session_id then
			for _, r in ipairs(j.routes or {}) do
				if r.available and r.model == id and r.provider == j.provider and r.reasoning_efforts
					and table.find(r.reasoning_efforts, j.effort) then
					item.effort, item.efforts = j.effort, {}
					for _, effort in ipairs(r.reasoning_efforts) do
						table.insert(item.efforts, { value = effort, label = effort })
					end
					break
				end
			end
		end
		table.insert(models, item)
	end
	store.catalog:set({ state = "ready", complete = true, models = models,
		harnesses = { { id = "jcode", label = "Jcode", auto = false } } })
end

function M.install()
	if installed then return end
	installed = true
	shared = require("@app/screens/chat/shared")
	store = require("@app/screens/chat/store")
	route = require("@app/screens/shell/route")
	require("@app/screens/chat/markers").install()
	ui.effect(function()
		local s = desktop:get()
		if not s.j then return end
		ui.batch(function()
			draft(s)
			transcript(s)
			catalog(s.j)
		end)
	end)
	ui.effect(function()
		M.text:get()
		M.cwd:get()
		M.mode:get()
		M.skill:get()
		M.pinned:get()
		M.sync()
	end)
end

function M.interrupt(id)
	local s = desktop:peek()
	if writable(s) and s.j.session_id == id and s.j.running then command("cancel") end
end

function M.attach()
	if editable(desktop:peek()) then fire("attach") end
end

-- A pinned draft skill is distinct from the delivery choice (send, queue, …).
-- Only pass supported glyphs to the native icon renderer.
local glyphs = {
	plan = "checklist", debug = "action-debug", ask = "chat-round-line", quiet = "moon",
	swarm = "users-group-rounded", multitask = "split-columns", selfdev = "file-code",
	moon = "moon", sun = "sun", crown = "star-bold", star = "star", pin = "pin",
}
local function skill_info(row)
	if type(row) == "string" then return row, glyphs[row], false end
	if type(row) ~= "table" then return nil end
	local name = row.name or row.id
	if type(name) ~= "string" then return nil end
	return name, glyphs[row.icon] or glyphs[name], row.mode == true
end

local function context_trigger(disabled, side)
	local chosen = ui.use_state(nil :: string?)
	local opened_for
	local function skills()
		local j = desktop:get().j
		return j and j.skills or {}
	end
	local function icon()
		local selected = M.skill:get()
		if selected == "" or not M.pinned:get() then return "plus" end
		for _, row in ipairs(skills()) do
			local name, glyph = skill_info(row)
			if name == selected then return glyph or "pin" end
		end
		return glyphs[selected] or "pin"
	end
	local function label()
		local name = M.skill:get()
		if name == "" then return "Attach files or choose a skill" end
		return name .. (if M.pinned:get() then " · Pinned" else " · Next prompt only")
	end
	return Dropdown {
		value = chosen, label = "Jcode context", search = "Find a skill", width = 258,
		placement = { side = side, align = "start", offset = 6 },
		trigger = function(menu)
			return Button {
				id = "jcode-composer-menu", tone = "secondary", shape = "pill", size = "sm", icon = true,
				label = label, tooltip = label, disabled = disabled, on_click = menu.toggle,
				Icon { name = icon, size = 18 },
			}
		end,
		on_open = function()
			local j = desktop:peek().j
			opened_for = token
			if not j or not editable(desktop:peek()) then return end
			local caps = j.capabilities or {}
			if j.online and (table.find(caps, "draft_skills") or (j.session_id and table.find(caps, "runtime_commands"))) then
				command("details", { panel = "skills" })
			end
		end,
		items = function()
			local list = { { value = "attach", label = "Attach files…", icon = "paperclip" } }
			local selected = M.skill:get()
			if selected ~= "" then
				local toggle = if M.pinned:get() then "Use once" else "Pin"
				table.insert(list, { value = "pin", label = toggle .. " · " .. selected, icon = "pin" })
				table.insert(list, { value = "clear", label = "Clear skill", icon = "close" })
			end
			table.insert(list, { value = "skills", label = "Browse skills…", icon = "magic-stick" })
			local seen = {}
			for _, row in ipairs(skills()) do
				local name, glyph, mode = skill_info(row)
				if name and name ~= "" and not seen[name] then
					seen[name] = true
					table.insert(list, { value = "skill/" .. name, label = name,
						icon = glyph or (if mode then "pin" else "magic-stick"),
						tag = if mode then "Pin" else "Once" })
				end
			end
			return list
		end,
		on_choose = function(value)
			chosen:set(nil)
			if opened_for ~= token or disabled() or not editable(desktop:peek()) or submitting then return end
			if value == "attach" then M.attach()
			elseif value == "skills" then M.show("Skills")
			elseif value == "pin" and M.skill:peek() ~= "" then M.pinned:set(not M.pinned:peek())
			elseif value == "clear" then M.skill:set("") M.pinned:set(false)
			else
				for _, row in ipairs(desktop:peek().j.skills or {}) do
					local name, _, mode = skill_info(row)
					if name and value == "skill/" .. name then
						M.skill:set(name)
						M.pinned:set(mode)
						break
					end
				end
			end
		end,
	}
end

local function notice()
	local s = desktop:get()
	local j = s.j
	if not j then return nil end
	if not j.online then
		return { tone = "warning", text = j.error or "Connect to Jcode to start a chat", action = "Hosts" }
	elseif not writable(s) then
		return { tone = "info", text = "Managed session · Read only", action = "OpenRig" }
	elseif s.draft.uncertain then
		if j.delivery == "Submitting" or j.delivery == "Awaiting acceptance" then
			return { tone = "info", text = j.delivery, spinner = true }
		end
		return { tone = "warning", text = "Review delivery in history before sending again", action = "Reviewed" }
	elseif j.egress then
		return { tone = "warning", text = j.egress, action = "Retry" }
	elseif j.transcript then
		return { tone = "info", text = j.transcript, action = "Insert", dismissable = true }
	elseif j.error or (s.notice and s.notice ~= "") then
		return { tone = "danger", text = j.error or s.notice }
	elseif s.can_undo then
		return { tone = "info", text = "Attachment removed", action = "Undo" }
	elseif not j.session_id and M.cwd:get() == "" then
		return { tone = "info", text = "Choose a project on " .. s.name, action = "Browse" }
	end
	return nil
end

local function leaf(path)
	return string.match(path, "[^/]+/?$") or path
end

-- Supply the same design-system controls used by the native page with live data.
function M.controls(session_id, model_open, slide)
	local model = ui.state("jcode.model", nil)
	local effort = ui.state("jcode.effort", nil)
	local project = ui.state("jcode.project", "none")
	local branch = ui.state("jcode.branch", nil)
	local function allowed()
		local s = desktop:peek()
		return editable(s) and s.j.online and s.j.session_id == session_id:peek()
	end
	ui.effect(function()
		local s = desktop:get()
		local j = s.j
		if not j then return end
		set(model, j.pending_model or j.model)
		set(effort, j.effort)
		local cwd = j.working_dir or M.cwd:get()
		set(project, if cwd ~= "" then cwd else "none")
	end)
	ui.effect(function()
		local id = model:get()
		local j = desktop:peek().j
		if id and allowed() and id ~= (j.pending_model or j.model) and table.find(j.models, id) then
			command("set_model", { model = id })
		end
	end)
	ui.effect(function()
		local value = effort:get()
		local j = desktop:peek().j
		if value and allowed() and j.session_id and j.effort and value ~= j.effort
			and model:peek() == j.model and not j.pending_model then
			command("effort", { effort = value })
		end
	end)
	ui.effect(function()
		if model_open:get() and allowed() then command("models") end
	end)
	ui.effect(function()
		local chosen = project:get()
		if allowed() and not session_id:peek() then
			set(M.cwd, if chosen == "none" then "" else chosen)
			set(route.new_chat_project, chosen)
		end
	end)
	ui.effect(function()
		local now = route.current:get()
		if now.name ~= "session" and now.name ~= "home" then return end
		shared.focus:add(1)
	end)
	local projects = ui.computed(function()
		local s = desktop:get()
		local list, seen = {}, {}
		local function add(path)
			if path and path ~= "" and not seen[path] then
				seen[path] = true
				table.insert(list, { value = path, label = leaf(path), description = path, plain = true })
			end
		end
		add(M.cwd:get())
		for _, item in ipairs((s.j and s.j.catalog) or {}) do add(item.working_dir) end
		return list
	end)
	-- The original sidebar stores the chosen project until the host finishes
	-- opening the new draft. Consume it only in that draft's own catalog.
	ui.effect(function()
		local pick = route.project_pick:get()
		local s = desktop:get()
		if not pick or session_id:get() or not s.j or s.j.session_id or not s.j.online or not editable(s) then return end
		local path = pick.project
		if path == "none" then
			route.take_project()
			set(M.cwd, "")
		else
			for _, known in ipairs(projects:get()) do
				if known.value == path then
					route.take_project()
					set(M.cwd, path)
					break
				end
			end
		end
	end)
	local alerts = ui.computed(notice)
	return {
		editor_id = "draft", send_id = "send",
		disabled = function()
			local s = desktop:get()
			return not editable(s) or s.j.session_id ~= session_id:get()
		end,
		can_send = function()
			local s = desktop:get()
			return editable(s) and s.j.online and s.j.session_id == session_id:get() and not submitting
		end,
		running = ui.computed(function()
			local s = desktop:get()
			return writable(s) and s.j.running == true
		end),
		model = model, effort = effort,
		model_label = function()
			local j = desktop:get().j
			return j and (j.pending_model or j.model) or "Jcode"
		end,
		harnesses = function() return store.catalog:get().harnesses end,
		models = function() return store.catalog:get().models end,
		usage = function()
			local j = desktop:get().j
			if not j or not (j.prompt_tokens or j.budget) then return nil end
			return { tokens = j.prompt_tokens, window = j.budget }
		end,
		project = project, projects = projects, branch = branch, branches = {},
		on_new_project = function() if editable(desktop:peek()) then fire("folder") end end,
		branch_fixed = function()
			local s = desktop:get()
			if not s.j or not s.j.session_id then return nil end
			local cwd = s.j.working_dir
			return { device = s.name, project = cwd and leaf(cwd), worktree = false,
				name = s.workspace and s.workspace.branch }
		end,
		on_send = function()
			if allowed() and M.send() and not session_id:peek() then slide() end
		end,
		on_stop = function() M.interrupt(session_id:peek()) end,
		on_escape = store.escape,
		cargo = shared.cargo, on_attach = M.attach, context_trigger = context_trigger,
		on_remove_cargo = function(id) if editable(desktop:peek()) then fire("remove_file", { path = id }) end end,
		on_files = M.attach,
		dictating = ui.computed(function() return desktop:get().recording == true end),
		on_dictate = function()
			if allowed() then fire("voice", { action = if desktop:peek().recording then "finish" else "record" })
			else M.show("Hosts") end
		end,
		on_cancel_dictation = function() fire("voice", { action = "cancel" }) end,
		queue = ui.computed(function()
			local s = desktop:get()
			return if writable(s) then s.j.queue or {} else {}
		end),
		on_queue_edit = function() M.show("Queue") end,
		on_queue_send = function(id) if allowed() then command("interrupt", { id = id }) end end,
		on_queue_remove = function(id) if allowed() then command("remove", { id = id }) end end,
		on_queue_reorder = function(from, to)
			if not allowed() then return end
			local ids = {}
			for _, item in ipairs(desktop:peek().j.queue) do table.insert(ids, item.id) end
			if ids[from] and ids[to] then
				table.insert(ids, to, table.remove(ids, from))
				command("reorder", { ids = ids })
			end
		end,
		notice = alerts,
		on_notice_action = function()
			local alert = alerts:peek()
			local action = alert and alert.action
			if action == "Hosts" or action == "OpenRig" then M.show(action)
			elseif action == "Browse" then fire("folder")
			elseif action == "Reviewed" then fire("reviewed")
			elseif action == "Undo" then fire("undo_file")
			elseif action == "Retry" then command("retry_egress")
			elseif action == "Insert" and allowed() then
				M.text:append(desktop:peek().j.transcript or "")
				command("dismiss_transcript")
			end
		end,
		on_dismiss_notice = function() if desktop:peek().j.transcript then command("dismiss_transcript") end end,
		draft_key = function() return desktop:get().token end,
	}
end

return M
