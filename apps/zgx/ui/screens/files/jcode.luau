-- Adapt Zeron's files API to the active Harness attachment. The worker owns
-- paths, checkout validation, the disk and the PTY. Nothing runs at install.
local api = require("@app/screens/files/api") :: any
local paths = require("@app/screens/files/paths") :: any
local control = require("@ds/control")
local desktop = ui.shared("astra", {})
local wake = ui.state("jcode.files.wake", 0)
local started = ui.state("jcode.files.started", 0)
local M = {}
local queue = {}
local pending = nil
local prepared = nil

local function allowed(s)
	local w = s.workspace
	return w and s.j and s.j.online and not s.managed and w.can_browse
		and w.session ~= "" and s.j.session_id == w.session
end

local function matches(target, s)
	return target and allowed(s) and target.device == s.token and target.chat == s.workspace.session
		and target.root == s.workspace.cwd
end

local function signal()
	wake:set(wake:peek() + 1)
end

-- A single worker serves all file tabs. Serialize requests and reject replies
-- for an old tab even when both machines have the same path and session ID.
local function request(target, start)
	-- The chat composer and the link menu pass Zeron's display device.
	-- Resolve it once, before enqueuing, never after a host switch.
	local s = desktop:peek()
	if target and allowed(s) and target.chat == s.workspace.session and s.name
		and target.device == "jcode-" .. s.name and (not target.root or target.root == s.workspace.cwd) then
		target = { device = s.token, chat = target.chat, root = s.workspace.cwd }
	end
	return {
		after = function(_, ok, fail)
			table.insert(queue, { target = target, start = start, ok = ok, fail = fail })
			signal()
		end,
	}
end

local function complete(value, message)
	local job = pending
	pending = nil
	started:set(0)
	if message then
		if job.fail then job.fail({ message = message }) end
	else
		job.ok(value)
	end
	signal()
end

-- A Files refresh can be in flight before the host publishes its busy flag.
function M.pending()
	wake:get()
	return pending ~= nil or #queue > 0
end

local function send(action, value, nextStep, path)
	local s = desktop:peek()
	if not matches(pending.target, s) then return complete(nil, "offline") end
	local w = s.workspace
	pending.action, pending.value, pending.nextStep = action, value, nextStep
	pending.tree, pending.doc, pending.busy = w.tree_revision, w.document_revision, false
	pending.request, pending.notice = w.request_revision, s.notice
	ui.invoke("astra", { op = "workspace", token = s.token, arg = {
		action = action, value = value, root = pending.target.root, path = path, revision = w.document_revision,
	} })
end

local function pump(s)
	if not pending and #queue > 0 then
		pending = table.remove(queue, 1)
		started:set(wake:peek())
	end
	if not pending then return end
	if not matches(pending.target, s) then return complete(nil, "offline") end
	local w = s.workspace
	local action = pending.action
	if w.busy then
		pending.busy = action ~= nil
		return
	end
	if not action then return pending.start(w) end
	if s.notice and s.notice ~= "" and s.notice ~= pending.notice and (action == "save" or action == "allow_edit") then
		return complete(nil, s.notice)
	end
	-- A queued wake can still carry the error or result of the previous request.
	if pending.request == w.request_revision then return end
	if w.error ~= "" then return complete(nil, w.error) end
	local changed = if action == "files" or action == "toggle" then w.tree_revision ~= pending.tree
		elseif action == "open" or action == "allow_edit" then w.document_revision ~= pending.doc
		elseif action == "save" then w.notice == "Saved" and w.text == pending.value
		elseif action == "reveal" then w.notice == "Revealed in Finder" or pending.busy
		else pending.busy
	if changed then
		pending.nextStep(w)
	elseif pending.busy then
		complete(nil, "Workspace changed. Reopen the file.")
	end
end

local function listing(target, dir, w)
	local depth = 0
	if dir ~= "" then
		depth = nil
		for _, row in w.files do
			if row.dir and row.path == dir then
				if not row.expanded then
					return send("toggle", row.path, function(now) listing(target, dir, now) end)
				end
				depth = row.depth + 1
				break
			elseif row.dir and not row.expanded and string.sub(dir, 1, #row.path + 1) == row.path .. "/" then
				return send("toggle", row.path, function(now) listing(target, dir, now) end)
			end
		end
		if depth == nil then return complete(nil, "Folder unavailable") end
	end
	local entries = {}
	local prefix = if dir == "" then "" else dir .. "/"
	for _, row in w.files do
		if row.depth == depth and string.sub(row.path, 1, #prefix) == prefix then
			table.insert(entries, {
				name = row.label, path = row.path, dir = row.dir, ignored = false,
				kind = if row.dir then "directory" else "file", readonly = not w.local_owner,
			})
		end
	end
	complete({ checkout = target.device, here = w.local_owner, can_move = false, can_delete = false,
		truncated = w.tree_truncated == true, entries = entries })
end

local function guide(s)
	local w = s.workspace
	if not allowed(s) or not s.ade or s.ade.granted ~= true then return nil end
	local h = w.highlight
	if h and h.path == w.path then return h end
	return nil
end

local function read(target, path, offer)
	return request(target, function(w)
		local function opened(w)
			if w.path ~= path and w.path ~= w.cwd .. "/" .. path then
				return complete(nil, "File response did not match the selected path")
			end
			complete({
				path = path, checkout = target.device, text = w.text, size = #w.text,
				hash = tostring(w.document_revision), encoding = "utf8", here = false,
				readonly = if w.editable then nil else "readOnly",
				edit_offer = w.edit_offer,
				edit_host = if w.edit_offer then w.host else nil,
			})
		end
		-- The broker has just read and validated this exact document. Reuse
		-- it once, so a remote attachment needs only one SDK round trip.
		local h = guide(desktop:peek())
		if offer then
			if w.path ~= path or w.edit_offer ~= offer or desktop:peek().j.read_only then
				return complete(nil, "This file changed. Reopen it to request editing.")
			end
			return send("allow_edit", offer, opened, path)
		end
		if h and h.id == prepared and h.path == path then
			prepared = nil
			return opened(w)
		end
		send("open", path, opened)
	end)
end

local function write(target, edit)
	return request(target, function(w)
		if (not w.local_owner and not w.remote_edit) or desktop:peek().j.read_only
			or edit.checkout ~= target.device or type(edit.base) ~= "string" then
			return complete(nil, "Read-only attachment")
		end
		local function save(now)
			if now.path ~= edit.path or not now.editable or now.text ~= edit.base then
				return complete(nil, "File changed. Reopen before saving.")
			end
			send("save", edit.text, function(saved)
				if saved.path ~= edit.path or saved.text ~= edit.text then
					return complete(nil, "Save not confirmed. Reopen before retrying.")
				end
				complete({ status = "written", hash = tostring(saved.document_revision), size = #edit.text })
			end, edit.path)
		end
		if w.path == edit.path and tostring(w.document_revision) == edit.hash then
			save(w)
		else
			send("open", edit.path, save)
		end
	end)
end

local function unsupported()
	return { after = function(_, _, fail)
		if fail then fail({ message = "Unavailable for this attachment" }) end
	end }
end

local function may_comment(target)
	local s = desktop:get()
	return matches(target, s) and not s.j.read_only and s.draft and not s.draft.uncertain
end

local function comment(target, view, draft, value, context)
	local ds = require("@ds")
	local voice = require("@app/screens/chat/feedback_voice")
	local chat = require("@app/screens/chat/jcode")
	local path = draft:peek().path
	local slot = "review-" .. view.id .. "-" .. path .. "-" .. tostring(draft:peek().line)
	local function locked()
		local current, doc = draft:get(), view.doc:get()
		return not may_comment(target) or not current or current.path ~= path or not doc or doc.path ~= path
	end
	local function clear()
		if value:peek():find("[#draft-",1,true) and desktop:peek().token == target.device then
			ui.invoke("astra",{token=target.device,op="reply_file",arg={scope="review",key=path,discard=true}})
		end
		draft:set(nil)
		value:set("")
	end
	local function unavailable()
		return locked() or voice.pending(slot) or not string.find(value:get(), "%S")
	end
	local function append()
		if unavailable() then return end
		local body = string.match(value:peek(), "^%s*(.-)%s*$") or ""
		if chat.append_review(target.device, target.chat, path, draft:peek().line, body) then clear() end
	end
	return ds.InlineBlock {
		inset = context.inset, joined = context.joined, reveal = context.reveal,
		ds.Text { function()
			local note = draft:get()
			return if note then note.path .. ":" .. tostring(note.line) else ""
		end, literal = true, style = "caption", tone = "secondary", truncate = true },
		voice.field({ input_id = "code-review-body", reply={scope="review",key=path,button="code-review-attach"}, value = value, placeholder = "Review comment",
			rows = 2, max_rows = 5, w_full = true, size = "sm", disabled = locked, dictation = false },
			slot, true, locked),
		ui.row { items = "center", justify = "end", gap = "$space.1",
			ds.Button { "Cancel", id = "code-review-cancel", tone = "ghost", size = "sm", on_click = clear },
			ds.Button { "Add to draft", id = "code-review-add", tone = "secondary", size = "sm",
				disabled = unavailable, on_click = append },
		},
	}
end

-- File edits have a different lifetime from a checkout. Keep only the
-- text and merge base for a live tab. Never carry an edit grant, document
-- handle or a pending request over a transport reconnect.
local Buffers = require("@app/screens/files/buffers")

function M.install()
	if api.jcode then return end
	api.jcode = true
	api.buffer_store = Buffers.open
	api.comment, api.may_comment = comment, may_comment
	local route = require("@app/screens/shell/route")
	local shown = nil
	ui.effect(function()
		local s = desktop:get()
		local h = guide(s)
		if not h or shown == h.id or route.current:get().session ~= s.workspace.session then return end
		local target = { device = s.token, chat = s.workspace.session, root = s.workspace.cwd }
		ui.after(0, function()
			local now = desktop:peek()
			local active = guide(now)
			if not active or active.id ~= h.id or shown == h.id or not matches(target, now)
				or route.current:peek().session ~= target.chat then return end
			shown, prepared = h.id, h.id
			require("@app/screens/panel").open_file(target.chat, h.path)
		end)
	end)
	api.guide = function(target, path)
		local s = desktop:get()
		local h = guide(s)
		-- A guide already shown in another tab must not block a user's return.
		if not path and h and h.id == shown and h.id ~= prepared then return nil end
		if h and matches(target, s) and (not path or h.path == path) then return h, s.workspace.text end
		return nil
	end
	api.current_offer = function(target, path, offer)
		local s = desktop:peek()
		return matches(target, s) and not s.j.read_only and s.workspace.path == path and s.workspace.edit_offer == offer
	end
	api.close_document = function(target, path, hash)
		local s = desktop:peek()
		if not matches(target, s) or s.j.read_only or pending or #queue > 0 then return end
		local w = s.workspace
		if w.busy or tostring(w.document_revision) ~= hash or (w.path ~= path and w.path ~= w.cwd .. "/" .. path) then return end
		ui.invoke("astra", { token = target.device, op = "workspace",
			arg = { action = "close_document", root = target.root, path = w.path, revision = w.document_revision } })
	end
	api.dismiss_guide = function(target, id)
		local s = desktop:peek()
		local h = guide(s)
		if not h or h.id ~= id or not matches(target, s) then return end
		ui.invoke("astra", { token = s.token, op = "workspace",
			arg = { action = "dismiss_highlight", value = id, root = target.root } })
	end
	paths.target_of = function(_, session)
		local chat = control.value(session)
		local id = if type(chat) == "table" then chat.id else chat
		local s = desktop:get()
		if not allowed(s) or s.workspace.session ~= id then return nil end
		local target = { device = s.token, chat = id, root = s.workspace.cwd, owner = s.workspace.local_owner }
		if s.id and s.bookmark_key and not s.j.read_only then
			target.tab = s.id
			target.buffer_key = Buffers.key(s)
		end
		return target
	end
	api.list = function(target, dir)
		return request(target, function(w)
			if dir == "" or w.tree_revision == 0 or w.query ~= "" then
				send("files", "", function(tree) listing(target, dir, tree) end)
			else
				listing(target, dir, w)
			end
		end)
	end
	api.search = function(target, query)
		return request(target, function()
			send("files", query, function(w)
				if w.query ~= query then return complete(nil, "Search superseded") end
				complete(w.files)
			end)
		end)
	end
	api.read, api.write = read, write
	api.image = function(target, path)
		return { after = function(_, ok, fail)
			local s = desktop:peek()
			if not matches(target, s) then return fail({message = "offline"}) end
			local w = s.workspace
			local payload = string.match(w.image, "^data:image/[%w]+;base64,(.+)$")
			if not payload or (w.path ~= path and w.path ~= w.cwd .. "/" .. path) then
				return fail({message = "Image unavailable"})
			end
			ui.decode_image(payload):after(function(bitmap)
				if matches(target, desktop:peek()) then ok({src = bitmap}) end
			end, fail)
		end }
	end
	api.reveal = function(target, path)
		return request(target, function(w)
			if not w.local_owner then return complete(nil, "Local files only") end
			send("reveal", path, function() complete(true) end)
		end)
	end
	api.move, api.delete, api.create, api.open_external = unsupported, unsupported, unsupported, unsupported
	api.search_content = nil
	api.frames = function() return {} end
	-- There is no continuous watcher. Refresh when returning to the viewer.
	api.watch = function() return { after = function(_, ready) ready({ kept = false }) end } end
	api.unwatch = function() end
	-- Frequent streaming updates must not keep restarting the deadline.
	ui.effect(function()
		if started:get() == 0 then return end
		local job = pending
		ui.after(30000, function()
			if job and pending == job then complete(nil, "Workspace request timed out. Refresh before retrying.") end
		end)
	end)
	ui.effect(function()
		wake:get()
		local s = desktop:get()
		if api.prune and s.workspace_tokens then api.prune(s.workspace_tokens) end
		pump(s)
	end)
end

return M
