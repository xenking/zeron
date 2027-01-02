-- Adapter for the original chat store and composer. The desktop host owns
-- session identifiers, submitted drafts, staged files and acknowledgement.
local Inline = require("@app/screens/chat/inline_media")
local media
local Pastes = require("@app/screens/chat/pastes")
local Results = require("@app/screens/chat/results")
local ReplyImages = require("@app/screens/chat/reply_images")
local Lightbox = require("@ds/lightbox")
local Routes = require("@app/screens/chat/routes")
local Skills = require("@app/screens/chat/skills")
local Quote = require("@ds/quote")
local Button = require("@ds/button")
local Delivery = require("@app/screens/chat/delivery")
local M = {}
local desktop = ui.shared("astra", {})
local panel = ui.shared("astra.panel", "")
local Capture = require("@app/screens/chat/voice_capture")
local voiceTargets = ui.shared("astra.voice.comments", {})
local installed = false
local shared, store, route
local token, previous, submitting
M.text = ui.shared("chat.composer.text", "")
M.cwd = ui.shared("astra.cwd", "")
M.skill = ui.shared("astra.skill", "")
M.pins = ui.shared("astra.pins", {})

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

local shortcuts = {
	Models = "Model picker", Routing = "Accounts", Usage = "Accounts", Context = "Context",
	Skills = "Skills", Mode = "Modes", Tools = "MCP",
}
function M.show(name)
	if name == "Voice" then route.settings("voice") return end
	local target = shortcuts[name]
	local menus = require("@app/screens/chat/agent_menu")
	if target then
		if menus.show(target) then panel:set("") return end
		-- A disconnected session has no mutable popovers.
		local s = desktop:peek()
		if s.j and not s.j.online then panel:set("Hosts") return end
		panel:set(name)
		return
	end
	menus.close()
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
	if changed or not previous or previous.shared_edit ~= d.shared_edit or previous.parked ~= d.parked or (previous.uncertain and not d.uncertain) then
		Pastes.restore(d.pastes)
	end
	if changed then
		previous, submitting = nil, nil
		token = s.token
		shared.atoms:set({})
		shared.quotes:set({})
		shared.chosen:set({})
		shared.focus:add(1)
	end
	-- The standard composer clears its editor after on_send. Do not write
	-- that clear through to the durable draft until the server accepts it.
	local refresh = submitting and not d.uncertain
	if refresh then submitting = nil end
	if not previous or previous.cwd ~= d.cwd then set(M.cwd, d.cwd or "") end
	if not previous or previous.skill ~= d.skill then set(M.skill, d.skill or "") end
	if not previous or table.concat(previous.pins or {}, "\0") ~= table.concat(d.pins or {}, "\0") then
		M.pins:set(d.pins or {})
	end
	local staged, images, videos = {}, 0, 0
	for n, path in ipairs(d.files or {}) do
		local name = string.match(path, "[^/]+$") or path
		local ext = string.match(string.lower(name), "%.(%w+)$")
		local mediaInfo = d.media and d.media[n]
		local image = if mediaInfo then mediaInfo.kind == "image" else shared.is_image(name)
		local meta
		if image or ext == "gif" then
			images += 1
			meta = "Image " .. images
		elseif ext == "mp4" or ext == "mov" or ext == "webm" then
			videos += 1
			meta = "Video " .. videos
		end
		table.insert(staged, {
			meta = meta, index = if image then images else nil,
			id = path, kind = if image then "image" else "file",
			name = name, src = if image then path else nil,
		})
	end
	if videos == 0 then
		for _, item in ipairs(staged) do item.index = nil end
	end
	local items = {}
	for n, info in ipairs(d.media or {}) do
		local owner, key = token, info.key
		table.insert(items, { key = key, token = owner, name = staged[n].name, kind = info.kind,
			meta = staged[n].meta,
			release = function() ui.invoke("astra.close_draft_media", owner) end,
			read = function(thumb)
				return ui.call("astra.draft_media", {token = owner, key = key, thumbnail = thumb})
			end,
			valid = function(state)
				return state.token == owner and state.draft and state.draft.text:find(key,1,true) ~= nil
			end,
			remove = function()
				if token == owner and editable(desktop:peek()) then media.remove(key) end
			end })
	end
	if refresh or (not submitting and (not previous or previous.shared_edit ~= d.shared_edit or previous.text ~= d.text)) then
		local incoming = not previous or previous.shared_edit ~= d.shared_edit
		media.restore(token, d.text or "", items, nil, if incoming then d.caret else nil)
	end
	local old = shared.cargo:peek()
	local same = #old == #staged
	for i, item in ipairs(staged) do
		if not old[i] or old[i].id ~= item.id then same = false break end
	end
	if not same then shared.cargo:set(staged) end
	previous = d
end

local function words()
	local text = media.encode()
	local quotes = shared.quotes:peek()
	if next(quotes) then return Quote.expand(text, Quote.kept(text, quotes)) end
	return text
end

function M.sync()
	if not previous or submitting or not editable(desktop:peek()) then return end
	fire("draft", { inline = true, text = words(), caret = media.caret(), pastes = Pastes.selected(words()), cwd = M.cwd:peek(), mode = "send",
		skill = M.skill:peek(), pins = M.pins:peek() })
end

-- A file comment is a draft edit. Keep the ordinary composer responsible
-- for persistence, attachments, quoting, and the eventual Send gesture.
function M.append_review(owner, session, path, line, body)
	local s = desktop:peek()
	if submitting or not previous or not editable(s) or not s.j.online
		or s.token ~= owner or s.j.session_id ~= session or body == "" then return false end
	if body:find("[#draft-",1,true) then
		M.sync()
		local updated = ui.call_sync("astra.adopt_review", {
			token = owner, session = session, path = path, line = line, body = body, before = words(),
		})
		if not updated then return false end
		draft({token=owner, draft=updated})
		return true
	end
	local before = M.text:peek()
	local separator = if before == "" then "" else "\n\n"
	M.text:set(before .. separator .. "Review " .. path .. ":" .. tostring(line) .. "\n" .. body)
	return true
end

local function clear_command(text)
	return string.match(text, "^%s*/cls%s*$") or string.match(text, "^%s*/clear%-view%s*$")
end

local skillAdapter = { state = desktop, cmd = command, fire = fire, cwd = M.cwd, text = M.text, skill = M.skill,
	pins = M.pins, local_command = clear_command }
local slash = {
    ["/voice"] = "Voice",
	["/models"] = "Models", ["/context"] = "Context", ["/skills"] = "Skills",
	["/tools"] = "Tools", ["/queue"] = "Queue", ["/usage"] = "Usage",
	["/swarm"] = "Swarm", ["/routing"] = "Routing", ["/todos"] = "Todos",
	["/mode"] = "Mode", ["/results"] = "Results", ["/files"] = "Files", ["/git"] = "Git", ["/hosts"] = "Hosts",
}

function M.send()
	local s = desktop:peek()
	if submitting or not editable(s) or not s.j.online or s.draft.shared_conflict then return false end
	if s.recording or s.j.transcribing or s.j.transcript or s.j.rollout then return false end
	local text = words()
	-- /cls and /clear-view only affect this attachment. /clear is a
	-- separate server operation and must never match by prefix.
	if clear_command(text) then
		require("@app/screens/chat/markers").clear_view(s)
		M.text:set("")
		M.sync()
		return false
	end
	local target = slash[string.match(text, "^%s*(/[%a]+)%s*$") or ""]
    if #s.draft.files==0 and (string.match(text,"^%s*/btw%s*$") or string.match(text,"^%s*btw%s*$")) then
        target="Topics"
    end
	if target then
		M.text:set("")
		M.sync()
		M.show(target)
		return false
	end
	local delivery = if string.match(text, "^%s*/btw%s") then "send" else Delivery.mode(s.j)
	M.sync()
	submitting = true
	fire("send", { text = text, delivery = delivery })
	return true
end

-- Live deltas use stream:<id>. The same message in a later history page
-- carries its server ID. Prefer an exact match on a still-live tab.
function M.restore_anchor(place)
	local id = place.id
	if type(id) ~= "string" or id:sub(1, 7) ~= "stream:" then return place end
	local saved = id:sub(8)
	local found = false
	for _, row in ipairs(desktop:peek().j.rows or {}) do
		if row.id == id then return place end
		if row.id == saved and row.role == "assistant" then found = true end
	end
	return if found then { id = saved, dy = place.dy } else place
end

function M.scroll_key(id)
	local s = desktop:get()
	if not s.j or not s.j.online or id ~= s.j.session_id then return nil end
	return s.bookmark_key
end

-- A copied message and its unfocused split have no interactive media tiles.
-- Leave literal markers alone unless this row owns the attachment.
local function fileLabels(text, files, markdown)
	if not files then return text end
	return (text:gsub("%[#file (%d+)%]", function(number)
		local file = files[tonumber(number)]
		if not file or file.ordinal ~= tonumber(number) then return nil end
		local name = if markdown then file.name:gsub("([%[%]<>\\_*])", "\\%1") else file.name
		return "[" .. name .. "]"
	end))
end

-- Live neighbours share the focused transcript's projection, without
-- replacing the active composer, image owner or keyboard target.
local function clock(ms)
	if type(ms) ~= "number" or ms <= 0 then return nil end
	local ok, text = pcall(os.date, "%H:%M", math.floor(ms / 1000))
	return if ok then text else nil
end

function M.messages(j, owner, scope, passive)
	local messages, live, reply = {}, { id = "", text = "" }, nil
	local tool, images
	j = require("@app/screens/chat/markers").view(j, owner, scope)
	local display = require("@app/screens/chat/display_mode")
	local rows, clean, activity = display.rows(j, scope)
	for i, row in ipairs(rows) do
		local role = string.lower(row.role)
		local report = row.html_report
		if role == "tool" and report and report.session == j.session_id then
			local key = tostring(owner) .. "/html/" .. report.id
			messages[i] = { id = key, role = "assistant", text = "", blocks = {
				{ id = key, kind = "jcode_surface", card = report, token = owner, html = true,
					session = j.session_id, passive = passive or j.read_only },
			} }
			continue
		end
		local mine = role == "user" or role == "human" or role == "jarvis_user"
		local body = if role == "tool" then Results.summary(row, (j.background or {}).tasks) else row.text
		local history, attachments, blocks
		local detail = row.detail or {}
		if passive then body = fileLabels(body, detail.files, true) end
		if not passive and ((row.images and #row.images > 0) or (detail.files and #detail.files > 0)) then
			images = images or require("@app/screens/chat/history_media")
			history, attachments = images.project(row, owner, j.session_id)
		end
		if mine and row.dictated then
			if history then history.text = body end
			body = string.gsub(body, "%[#image (%d+)%]", "[Image #%1]")
			body = string.gsub(body, "%[#img_(%x+)%]", function(hash)
				return if #hash == 32 then "[Image]" else nil
			end)
		end
		if row.work then
			body = if passive then require("@app/screens/chat/trace/view").workLabel(row) else ""
		elseif row.event then
			body = row.event.summary
			blocks = { require("@app/screens/chat/history_events").block(row, owner) }
		elseif not mine and role ~= "assistant" and role ~= "tool" and role ~= "compaction" and role ~= "media" then
			body = "**" .. row.role:gsub("_", " ") .. "**  " .. body
		end
		local streaming = j.running and row.id == j.rows[#j.rows].id and role == "assistant" and not (history and body == "")
		if streaming then live = { id = row.id, text = body } end
		if role == "tool" and not row.event then
			tool = tool or require("@app/screens/chat/tool_result")
			blocks = { tool.block(row, owner) }
		end
		if history and not mine and not blocks and not streaming and not detail.hidden and detail.files then
			for _, file in ipairs(detail.files) do
				if string.find(body, "[#file " .. file.ordinal .. "]", 1, true) then
					history.inline = body
					history.key ..= ".inline"
					break
				end
			end
		end
		local timed = mine or role == "assistant" or (row.event and row.event.decision)
		messages[i] = { id = row.id, role = if mine then "user" else "assistant", text = body, tight = true, work = if not passive then row.work else nil,
			decision = row.event and row.event.decision,
			clock_mode = if timed then (if clean then "hover" else "always") else nil,
			at = if timed then clock(row.timestamp_ms) else nil,
			full_only = not clean and not display.visible(row),
			trace = if not passive and not detail.hidden then row.trace else nil, trace_owner = if not passive then owner else nil,
			turn_label = if role == "assistant" and not row.trace and not row.skip_duration then Results.turn(detail) else nil,
			dictated = if mine then row.dictated else nil,
			history = history,
			attachments = attachments, blocks = blocks,
			streaming = streaming, model = if streaming then j.model else nil }
		if role == "assistant" then reply = messages[i] end
	end
	if j.surfaces and #j.surfaces > 0 then
		require("@app/screens/chat/surfaces").attach(messages, rows, j, owner, passive)
	end
	if activity then
		local tail = messages[#messages]
		if tail and tail.streaming then
			tail.activity = activity
		else
			table.insert(messages, { id = "activity:" .. tostring(j.session_id), role = "wake",
				text = "", waiting = "working", tight = true, activity = activity })
		end
	end
	return messages, live, reply
end

local picture_owner, picture_access
local function transcript(s)
	local j = s.j
	local id = j.session_id
	local owner = if j.online and id then s.token else nil
	if picture_owner and (owner ~= picture_owner or picture_access ~= s.can_preview) then
		Lightbox.close()
		ReplyImages.forget()
	end
	picture_owner, picture_access = owner, s.can_preview
	local messages = {}
	local session = nil
	local live = { id = "", text = "" }
	if j.online and id then
		local title = id
		for _, item in ipairs(j.catalog or {}) do
			if item.id == id then title = item.title break end
		end
		session = {
			id = id, state = "ready", title = title, cwd = j.working_dir, picture_owner = owner, can_preview = s.can_preview,
			harness = "jcode", running = j.running, model = j.model, model_label = j.model,
			effort = j.effort, context_tokens = j.prompt_tokens, context_window = j.budget,
		}
		local reply
		messages, live, reply = M.messages(j, owner, s.bookmark_key)
		if owner and s.managed and s.rig and s.rig.decision_owner == owner then
			for _, request in ipairs(s.rig.rows or {}) do
				local key = owner .. "/decision/" .. request.actions[1].id
				local block = { id = key, kind = "rig_decision", request = request, owner = owner }
				table.insert(messages, { id = key, role = "assistant", text = "", blocks = { block } })
			end
		end
		if reply and owner and not s.managed and not j.read_only then
			reply.reply_owner = owner
		end
	end
	store.session:set(session)
	store.messages:set(messages)
	store.draft:set(live)
end

function M.install()
	if installed then return end
	installed = true
	shared = require("@app/screens/chat/shared")
	media = Inline.bind(M.text, shared.atoms)
	store = require("@app/screens/chat/store")
	route = require("@app/screens/shell/route")
	require("@app/screens/chat/markers").install()
	ui.effect(function()
		local s = desktop:get()
		if not s.j then return end
		ui.batch(function()
			draft(s)
			transcript(s)
			store.catalog:set(Routes.catalog(s.j))
		end)
	end)
	-- Loading a preview updates atom styles without editing the draft. Only
	-- the serialized text should trigger a write through the host.
	local content = ui.computed(function()
		M.text:get()
		shared.atoms:get()
		return words()
	end)
	ui.effect(function()
		content:get()
		M.cwd:get()
		M.skill:get()
		M.pins:get()
		M.sync()
	end)
end

function M.interrupt(id)
	local s = desktop:peek()
	if writable(s) and s.j.session_id == id and s.j.running then command("cancel") end
end

function M.attach()
	if editable(desktop:peek()) and not submitting then fire("attach", { selection = media.selection() }) end
end

function M.attach_files(files)
	shared.dropping:set({})
	if not editable(desktop:peek()) or submitting then return end
	local paths = {}
	for _, file in ipairs(files) do
		if file.path then table.insert(paths, file.path) end
	end
	if #paths > 0 then fire("attach", { paths = paths, selection = media.selection() }) end
end

local function paste_image()
	if not editable(desktop:peek()) or submitting then return false end
	local owner, selection = token, media.selection()
	ui.clipboard.read_image():after(function(image)
		if image and token == owner and editable(desktop:peek()) and not submitting then
			fire("attach", { image = image, selection = selection })
		end
	end)
	return true
end

local function notice()
	local s = desktop:get()
	local j = s.j
	if not j then return nil end
	if not j.online then
		if s.notice and s.notice ~= "" then return { tone = "danger", text = s.notice } end
		return if j.error and panel:get() ~= "Hosts" then { tone = "warning", text = j.error, action = "Hosts" } else nil
	elseif not writable(s) then
		return nil
	elseif j.rollout then
		return { tone = "info", text = j.rollout, waiting = true, action = if j.cancellable_rollout then "Cancel wait" else nil, id = j.cancellable_rollout }
	elseif s.draft.uncertain then
		if j.delivery == "Submitting" or j.delivery == "Awaiting acceptance" then
			return { tone = "info", text = j.delivery, spinner = true }
		end
		return { tone = "warning", text = "Review delivery in history before sending again", action = "Reviewed" }
	elseif Routes.blocked(j) then
		return { tone = "warning", text = Routes.blocked(j), action = "Choose model" }
	elseif j.egress then
		return { tone = "warning", text = j.egress, waiting = true, action = "Retry" }
	elseif j.error or (s.notice and s.notice ~= "") then
		return { tone = "danger", text = j.error or s.notice }
	end
	return nil
end

-- Supply the same design-system controls used by the native page with live data.
function M.controls(session_id, model_open, slide)
	local replying = ui.computed(require("@app/screens/shell/view").inline_answer)
	local model = ui.state("jcode.model", nil)
	local effort = ui.state("jcode.effort", nil)
	local function allowed()
		local s = desktop:peek()
		return editable(s) and s.j.online and not submitting and s.j.session_id == session_id:peek()
	end
	local function can_send()
		local s = desktop:get()
		return not replying:get() and editable(s) and s.j.online and s.j.session_id == session_id:get() and not submitting
			and not s.draft.shared_conflict and not s.recording and not s.j.transcribing and not s.j.transcript and not s.j.rollout and not s.j.route_blocked and not Routes.blocked(s.j)
			and #(Skills.context(s.j).pending or {}) == 0
	end
	ui.effect(function()
		local s = desktop:get()
		local j = s.j
		if not j then return end
		set(model, j.pending_model or j.model)
		set(effort, j.effort)
	end)
	-- A restored draft may name a route removed while the app was closed.
	-- Show the native picker once. Dismissing it keeps the draft untouched.
	local offered
	ui.effect(function()
		local s = desktop:get()
		local j = s.j
		if not j or j.session_id or not j.online or not j.pending_model or not Routes.blocked(j) then
			offered = nil
			return
		end
		local key = s.token .. "/" .. j.pending_model
		if offered == key or not allowed() or panel:get() ~= "" or route.current:get().name ~= "home" then return end
		offered = key
		ui.after(0, function()
			local now = desktop:peek()
			if offered == key and now.token == s.token and allowed() and not model_open:peek()
				and panel:peek() == "" and route.current:peek().name == "home"
				and Routes.blocked(now.j) then shared.open_model_picker() end
		end)
	end)
	-- A blank draft has no model snapshot yet. Ask once per attachment,
	-- without creating a session or pinning the current server default.
	local catalogFor
	ui.effect(function()
		local s = desktop:get()
		local j = s.j
		if s.new_draft and j and j.online and not j.session_id and not j.pending_model
			and not j.model and not j.route_blocked and not j.read_only and not s.managed
			and table.find(j.capabilities or {}, "draft_model_catalog") and catalogFor ~= s.token then
			catalogFor = s.token
			command("models")
		end
	end)
	ui.effect(function()
		if model_open:get() and allowed() then
			local j = desktop:peek().j
			if j.session_id or table.find(j.capabilities or {}, "draft_model_catalog") then command("models") end
		end
	end)
	local picker_owner
	ui.effect(function()
		local active = desktop:get().token
		local open, inspector = model_open:get(), panel:get()
		if picker_owner and active ~= picker_owner then picker_owner = nil end
		if open or inspector == "Models" then
			if allowed() then picker_owner = active end
		elseif picker_owner and inspector == "" then
			local owner = picker_owner
			picker_owner = nil
			-- Wait for the native layer's focus restoration. A replacement
			-- inspector keeps its own focus until the entire chain closes.
			ui.after(0, function()
				local page = route.current:peek().name
				if owner == token and allowed() and (page == "session" or page == "home")
					and not model_open:peek() and panel:peek() == ""
					and not require("@app/screens/shell/view").palette:peek() then
					shared.focus:add(1)
				end
			end)
		end
	end)
	ui.effect(function()
		local cwd = M.cwd:get()
		if not session_id:get() then set(route.new_chat_project, if cwd == "" then "none" else cwd) end
	end)
	ui.effect(function()
		local now = route.current:get()
		if now.name ~= "session" and now.name ~= "home" then return end
		shared.focus:add(1)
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
			local function choose(cwd)
				if cwd ~= path then return false end
				route.take_project()
				set(M.cwd, path)
				return true
			end
			if choose(M.cwd:get()) then return end
			for _, t in ipairs(s.tabs or {}) do
				if t.here and t.online and not t.managed and choose(t.cwd) then return end
			end
			for _, item in ipairs(s.j.catalog or {}) do
				if choose(item.working_dir) then return end
			end
		end
	end)
	local function turn_running()
		local s = desktop:get()
		return writable(s) and s.j.running == true
	end
	local tray = ui.use_state(nil)
	local edit = ui.use_state(nil)
	local function currentEdit()
		local ref = edit:get()
		local s = desktop:get()
		if ref and ref.token == s.token and writable(s) then
			for _, item in ipairs(s.j.queue or {}) do
				if item.id == ref.id and item.text == ref.text then return item end
			end
		end
		return nil
	end
	ui.effect(function()
		if edit:get() and not currentEdit() then edit:set(nil) end
	end)
	local function finish(cancelled)
		local ref = edit:peek()
		-- Replacing a message releases its hold on the server. On cancel
		-- release only a hold requested here, never a pre-existing pause.
		if cancelled and ref and ref.hold and currentEdit() and allowed() then
			command("hold", {id = ref.id, editing = false})
		end
		edit:set(nil)
		shared.focus:add(1)
	end
	local function interrupt(id)
		if not allowed() then return end
		local j = desktop:peek().j
		if j.rollout then tray:set("alerts") return end
		for _, item in ipairs(j.queue or {}) do
			if item.id ~= id then continue end
			if item.editing then M.show("Queue") return end
			command("interrupt", { id = id })
			return
		end
	end
	local alerts = ui.computed(notice)
	local last_wait
	ui.effect(function()
		-- Expose a blocked turn once per chat and reason. A manual fold must
		-- survive typing, streaming and subsequent snapshots of the same wait.
		local alert = alerts:get()
		local wait = if alert and alert.waiting then desktop:get().token .. "\0" .. alert.text else nil
		if wait and wait ~= last_wait then tray:set("alerts") end
		last_wait = wait
	end)
	local files = require("@app/screens/chat/file_mentions")(skillAdapter, shared)
	local modes = require("@app/screens/chat/modes")(skillAdapter, allowed, {
		files = files,
		attach = M.attach, show = M.show, folder = function() fire("folders", { action = "add" }) end,
	})
	local function mainClip()
		return Capture.in_prompt(desktop:get())
	end
	local function recording() return desktop:get().recording == true and mainClip() end
	local function waiting() return desktop:get().j.transcribing == true and mainClip() end
	local function cancel()
		if recording() then fire("voice", { action = "cancel" })
		elseif waiting() then Capture.discard(desktop:peek(), command) end
	end
	local voice
	local function dictate()
		local s = desktop:peek()
		if replying:peek() then return end
		if not allowed() then M.show("Hosts") return end
		if s.j.transcript or s.j.transcribing or (s.rig_voice and s.rig_voice.clip) or (s.recording and not recording()) then return end
		if not table.find(s.j.capabilities or {}, "transcribe_v1") then M.show("Voice") return end
		if s.recording then fire("voice", { action = "finish" }) return end
		if voiceTargets:peek()[s.token] then
			local targets = table.clone(voiceTargets:peek())
			targets[s.token] = nil
			voiceTargets:set(targets)
		end
		voice.focus()
		fire("voice", { action = "record", live = Capture.live(s) })
	end
	voice = Capture.bind({ value = M.text }, "", recording, waiting, dictate, cancel)
	local answering
	ui.effect(function()
		if replying:get() then
			answering = desktop:peek().token
			if model_open:peek() then model_open:set(false) end
		elseif answering then
			local owner = answering
			answering = nil
			ui.after(0, function()
				local page = route.current:peek().name
				if owner == token and panel:peek() == "" and (page == "session" or page == "home")
					and not require("@app/screens/shell/view").palette:peek() then voice.focus() end
			end)
		end
	end)
	voice.receive(function()
		return mainClip() and desktop:get().j.session_id == session_id:get() and allowed()
	end, command)
	voice.waiting = waiting
	voice.spinner = function() return Capture.spinner("voice-discard-pending", cancel) end
	voice.tooltip = function() return if Capture.live(desktop:get()) then "Dictate live with Soniox" else "Dictate" end
	return {
		editor_id = "draft", send_id = "send",
		replying = replying,
		placeholder = ui.computed(function()
			local s = desktop:get()
			if not writable(s) then return if s.managed then "Managed session · Read only" else "Read only" end
			return ui.t("chat.composer.placeholder"):get()
		end),
		disabled = function()
			local s = desktop:get()
			return not editable(s) or s.j.session_id ~= session_id:get()
		end,
		can_send = can_send,
		running = ui.computed(turn_running),
		busy_label = Delivery.label,
		busy_icon = Delivery.icon,
		composer_key = function()
			local item = currentEdit()
			return if item then ui.json.encode({desktop:get().token, item.id}) else "draft"
		end,
		edit_props = function() return Delivery.edit_props(desktop, currentEdit, command, finish, allowed) end,
		turn_running = turn_running,
		model = model, effort = effort,
		on_model = function(id)
			local j = desktop:peek().j
			if not allowed() or not Routes.can_switch(j) or not Routes.available(j, id) or not Routes.supports_pending(j, id)
				or not table.find(j.models, id) then return end
			-- Choosing the reported default explicitly also pins it to a new draft.
			if not j.session_id or j.route_blocked or id ~= (j.pending_model or j.model) then
				command("set_model", { model = id })
			end
		end,
		model_label = function()
			local j = desktop:get().j
			return j and (j.pending_model or j.model) or "Choose model"
		end,
		harnesses = function() return store.catalog:get().harnesses end,
		models = function() return store.catalog:get().models end,
		toolbar = require("@app/screens/chat/quick_controls")(skillAdapter, modes, allowed, M.show),
		mentions = files.combine(Skills.mentions(skillAdapter, slash)),
		mention_enabled = function(trigger)
			if not allowed() or submitting or modes.visible() or clear_command(M.text:get()) then return false end
			return trigger == "/" or trigger == "$" or (trigger == "@" and files.enabled())
		end,
		on_mention = function(item, trigger)
			if item.owner ~= token or not allowed() or submitting then return end
			if trigger == "@" then files.choose(item) return end
			if item.target == "Mode" then M.text:set("/mode ")
			elseif item.target then M.show(item.target)
			else Skills.select(skillAdapter, item.value, item.pin) end
		end,
		on_editor_key = function(e)
			if e.cmd and e.key=="Enter" and not e.shift and M.text:peek()=="" and #shared.cargo:peek()==0 then
				local list = desktop:peek().j.queue or {}
				if #list>0 then
					if can_send() then interrupt(list[#list].id) end
					return true
				end
			end
			if e.cmd and e.key == "/" and allowed() then
				local j = desktop:peek().j
				if j.session_id or table.find(j.capabilities or {}, "draft_model_catalog") then
					return shared.open_model_picker()
				end
			end
			return modes.key(e)
		end,
		on_send = function()
			if modes.key({key="Enter"}) then return end
			if allowed() and M.send() and not session_id:peek() then slide() end
		end,
		on_stop = function() M.interrupt(session_id:peek()) end,
		on_escape = store.escape,
		on_paste_text = function(text, editor)
            if not editable(desktop:peek()) or submitting then return false end
            local handled = Pastes.insert(M.text, text, editor)
            if handled then M.sync() end
            return handled
        end,
		atoms = shared.atoms, context_trigger = modes.attach, on_atom_press = media.open,
		focus_caret = media.focus_caret,
		on_files = M.attach_files,
		on_paste_image = paste_image,
		dictation = voice,
        above_draft = require("@app/screens/chat/skill_hint")(skillAdapter, function()
                local s = desktop:get()
                local _, current = require("@app/screens/chat/agent_menu").snapshot()
                return current ~= "Skills" and current ~= "Modes" and s.j and s.draft
                    and not submitting and s.j.session_id == session_id:get()
                    and not replying:get() and not modes.visible()
                    and not s.recording and not s.j.transcribing and not s.j.transcript
                    and not s.draft.shared_conflict and not alerts:get()
            end, function() M.show("Skills") end, allowed),
        draft_preview = ui.column {w_full=true,
			Delivery.strip {
				state = desktop, cmd = command, allowed = allowed, interrupt = interrupt,
				visible = function()
					local s = desktop:get()
					return writable(s) and s.j.session_id == session_id:get() and not currentEdit()
				end,
				edit = function(item)
					local s = desktop:peek()
					if s.recording or s.j.transcribing or s.j.transcript then return end
					local hold = not item.editing and table.find(s.j.capabilities or {}, "queued_prompt_editing") ~= nil
					edit:set({token = s.token, id = item.id, text = item.text, hold = hold})
					if hold then command("hold", {id = item.id, editing = true}) end
				end,
			},
            modes.picker,
            ui.show(function()
                local s = desktop:get()
                return s.draft and s.draft.shared_conflict ~= nil and not s.recording and not s.draft.uncertain
            end, function()
                local function choose(value)
                    local conflict = desktop:peek().draft.shared_conflict
                    if conflict then
                        fire("shared_draft", { choice = value, version = conflict.version, panel = conflict.panel })
                    end
                end
                return ui.column {w_full=true, px="$space.3", pt="$space.2", gap="$space.1",
                    ui.text { "Draft changed on another device", text_size="$font.size.sm", weight="$font.weight.medium", literal=true },
                    ui.text {function()return (desktop:get().draft.shared_conflict or {}).preview or "" end,
                        w_full=true, literal=true, truncate=true, text_size="$font.size.sm", color="$text.secondary" },
                    ui.row { w_full=true, items="center", gap="$space.1",
                        ui.div { grow=1 },
                        Button {"Use shared", id="shared-use", size="sm", shape="pill", on_click=function() choose("shared") end},
                        Button {"Keep mine", id="shared-keep", size="sm", shape="pill", tone="secondary", on_click=function() choose("mine") end},
                    },
                }
            end),
            ui.show(function()return desktop:get().draft and desktop:get().draft.shared_note ~= nil end,function()
                return ui.row {w_full=true,px="$space.3",pt="$space.2",items="center",
                    ui.text {function()return desktop:get().draft.shared_note or "" end, literal=true, text_size="$font.size.xs",
                        color="$text.secondary", truncate=true, min_w=0, grow=1},
                    ui.show(function() return desktop:get().draft.can_reshare == true end, function()
                        return Button { "Share again", id="shared-reopen", size="sm", shape="pill", tone="secondary",
                            on_click=function() fire("shared_reopen", {}) end }
                    end),
                }
            end),
            require("@app/screens/chat/approvals").composer({
                state=desktop, panel=panel, fire=fire, cmd=command,
                j=function() return desktop:get().j end,
                has=function(name) return table.find(desktop:get().j.capabilities or {},name)~=nil end,
                button=function(label,fn,tone,id,disabled)
                    return Button {label,id=id,size="sm",tone=tone or "ghost",on_click=fn,disabled=disabled}
                end,
            }),
            ui.show(modes.has_skill,function()
                return ui.row {w_full=true,px="$space.3",pt="$space.2",gap="$space.1",items="center",flex_wrap=true,
                    modes.skill}
            end),
            ui.show(function()
                local s = desktop:get()
                return s.j and s.j.online and writable(s) and panel:get() ~= "Decision" and not require("@app/screens/shell/view").inline_answer()
                    and s.j.decisions and s.j.decisions[1] ~= nil
            end,function()
                return ui.row {w_full=true,items="center",px="$space.3",py="$space.2",gap="$space.2",
                    require("@ds/text") {function()
                        local d = (desktop:get().j.decisions or {})[1]
                        if not d then return "" end
                        return (d.questions and d.questions[1] and d.questions[1].question) or d.title
                    end,style="body",grow=1,min_w=0,truncate=true},
                    Button {"Review",id="decision-review",size="sm",shape="pill",on_click=function()M.show("Decision")end},
                }
            end),
            require("@app/screens/chat/side_question") {
                state=desktop,command=command,show=M.show,open=function(id) fire("open",{id=id}) end,
            },
            require("@app/screens/chat/voice_preview") {
                state = desktop, command = command, active = allowed, panel = panel,
            },
            Capture.recovery("", nil, function()
                local s = desktop:get()
                return not replying:get() and allowed() and table.find(s.j.capabilities or {}, "transcribe_v1") ~= nil
            end, dictate),
        },
		on_dictate = dictate,
		alerts = ui.computed(function()
			local s = desktop:get()
			if not s.can_undo or not editable(s) then return {} end
			return { { id = "undo_file", tone = "info", title = "Attachment removed", action = "Undo" } }
		end),
		on_alert_action = function(id)
			if id == "undo_file" and editable(desktop:peek()) then fire("undo_file") end
		end,
		tray = tray,
		notice = alerts,
		on_notice_action = function()
			local alert = alerts:peek()
			local action = alert and alert.action
			if action == "Hosts" or action == "OpenRig" then M.show(action)
			elseif action == "Cancel wait" then command("cancel_rollout", { id = alert.id })
			elseif action == "Reviewed" then fire("reviewed")
			elseif action == "Retry" then command("retry_egress")
			elseif action == "Choose model" then shared.open_model:add(1)
			end
		end,
		draft_key = function() return desktop:get().token end,
	}
end

return M
