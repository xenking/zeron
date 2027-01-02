-- A session's page: its conversation, virtualized (ds/transcript), a reply streaming into it in place, and room at its foot for the composer, which docks there (s

local ds = require("@ds")
local jcode = if ui.shared("jcode", false):peek() then require("@app/screens/chat/jcode") else nil
local T = require("@ds/transcript")
local store = require("@app/screens/chat/store")
local route = require("@app/screens/shell/route")
local lanes = require("@app/screens/chat/lanes")
local TurnGlue = require("@app/screens/chat/turn_glue")
local shared = require("@app/screens/chat/shared")
local prefs = require("@app/screens/settings/prefs")
local ReplyImages = require("@app/screens/chat/reply_images")
local FileLinks = require("@app/screens/chat/file_links")
local LinkChips = require("@app/screens/chat/link_chips")
local LinkMenu = require("@app/screens/chat/link_menu")
local Find = require("@app/screens/chat/find")
local boundary = require("@app/screens/shell/boundary")

local pictures = ReplyImages.for_session(function(): any
	local s = store.session:get()
	if s and jcode and s.state ~= "missing" then
		if s.can_preview == false then return nil end
		return { id = s.id, device = s.picture_owner, cwd = s.cwd }
	end
	return if s and s.state ~= "missing" then s else nil
end)
local sessions = require("@account/sessions")
local sent_pictures = ReplyImages.for_attachments(function(): any
	local s = store.session:get()
	if not s or s.state == "missing" then
		return nil
	end
	if jcode then return { id = s.id, device = s.picture_owner } end
	return { id = s.id, device = s.device, cwd = s.cwd, here = sessions.here:get() }
end, if jcode then function(target, src)
	return ui.call("astra.history_image", { token = target.device, session = target.chat, src = src })
end else nil)

export type Id = string | () -> string? | State<string?> | nil

local Dock = require("@app/screens/chat/dock")

local function resolve(id: Id): () -> string?
	if type(id) == "string" then
		return function()
			return id
		end
	elseif type(id) == "function" then
		return id :: () -> string?
	elseif id ~= nil then
		local s = id :: any
		return function()
			return s:get()
		end
	end
	return function()
		local now = route.current:get()
		return if now.name == "session" then now.session else nil
	end
end

local SKELETON_AFTER = 400
local made = 0

local function loading(): Node
	return ui.column {
		id = "chat-session-loading",
		w_full = true,
		h_full = true,
		items = "center",
		pt = "$space.8",
		px = "$space.5",
		ui.column {
			w_full = true,
			max_w = function(): number
				return prefs.conversation_width:get()
			end,
			gap = "$space.3",
			ui.row { w_full = true, justify = "end", ds.Skeleton { w = 220, h = 36, rounded = "$zeron.prose.bubble.radius" } },
			ds.Skeleton { w = 120 },
			ds.Skeleton { w_full = true },
			ds.Skeleton { w = "80%" },
			ds.Skeleton { w = "60%" },
		},
	}
end

local function Session(id: Id?): Node
	local which = resolve(id :: any)
	local list = if jcode then ui.ref() else nil
	local first = if jcode then ui.use_state(nil :: string?) else nil
	local function open_link(target: string, edit: boolean?)
		local chat = string.match(target, "^zeron%-chat:([%w%-_]+)$")
		if chat then
			route.open_session(chat)
			return
		end
		local s = store.session:peek()
		local r = FileLinks.resolve(target, if s then s.cwd else nil)
		local id = which()
		if jcode and r and s and s.id == id then
			local document = FileLinks.document(s, r)
			if document then document("open") return end
			if r.outside then
				ds.toast.show { title = "File unavailable outside this session’s workspace", tone = "danger" }
				return
			end
		end
		local panel: any = boundary.load("@app/screens/panel")
		if r and not r.outside and panel and panel.open_file and id then
			local function editor()
				(panel.open_file :: any)(id, r.path, route.project:peek(), { line = r.line, column = r.column, end_line = r.end_line })
			end
			if jcode then
				local active = ui.shared("astra", {}):peek()
				if not s or s.id ~= id or active.token ~= s.picture_owner or not active.j
					or active.j.session_id ~= id or not active.j.online or active.managed then return end
				local preview = require("@app/screens/chat/media_preview")
				if not edit then
					preview.project(s, r, editor)
					return
				end
				preview.close()
			end
			editor()
		end
	end
	ui.effect(function()
		store.open(which())
	end)
	ui.on_cleanup(function()
		ui.after(0, function()
			if route.current:peek().name ~= "session" then
				store.open(nil)
			end
		end)
	end)
	local offset = shared.offset
	local room = Dock.room(function(): number
		return shared.dock_h:get()
	end, function(): number
		return shared.dock_target:get()
	end)
	local entering: { id: string, at_end: boolean }? = nil
	ui.effect(function()
		local s = which()
		if jcode and s then s = jcode.scroll_key(s) end
		local left = shared.shown:peek()
		if s and s ~= left then
			ui.batch(function()
				local places = table.clone(shared.places:peek())
				if left then
					places[left] = shared.anchor:peek()
				end
				local back = places[s]
				if jcode and back then back = jcode.restore_anchor(back) end
				shared.places:set(places)
				entering = { id = s, at_end = back == nil }
				offset:set(T.PAST_END)
				shared.anchor:set(back)
				shared.shown:set(s)
			end)
		end
	end)
	made += 1
	local waited = ui.state(`chat_session_waited_{made}`, "")
	ui.effect(function()
		local want = which()
		waited:set("")
		if want then
			ui.after(SKELETON_AFTER, function()
				if which() == want then
					waited:set(want)
				end
			end)
		end
	end)
	local kind = ui.computed(function(): string
		local s = store.session:get()
		local want = which()
		if not want then
			return "missing"
		end
		if not s or s.id ~= want or s.state == "loading" then
			return if waited:get() == want then "loading" else "waiting"
		end
		return s.state
	end)
	local session = ui.computed(function(): string?
		return which()
	end)
	local zone = shared.drop_zone("session")
	return ui.column {
		id = "chat-session",
		provide = { session = session },
		on_file_hover = zone.on_file_hover,
		on_file_drop = zone.on_file_drop,
		drop_when = zone.drop_when,
		on_drag_over = zone.on_drag_over,
		on_drag_leave = zone.on_drag_leave,
		on_hover = zone.on_hover,
		on_drop = zone.on_drop,
		w_full = true,
		h_full = true,
		min_h = 0,
		on_key = function(e): boolean
			if e.key == "Escape" and not e.shift and not e.cmd and not e.alt then
				return store.escape()
			end
			return false
		end,
		ui.presence(kind, function(k: string): Node
			if k == "waiting" then
				return ui.div { w_full = true, h_full = true }
			elseif k == "loading" then
				return loading()
			elseif k == "missing" then
				return ds.EmptyState {
					icon = "chat-round-line",
					title = ui.t("chat.session.missing_title") :: any,
					body = ui.t("chat.session.missing_body") :: any,
					action = {
						label = ui.t("chat.session.new_chat") :: any,
						on_click = function()
							route.new_chat(nil)
						end,
					},
					fill = true,
				}
			elseif k == "offline" then
				return ds.EmptyState {
					icon = "wifi-off",
					title = ui.t("chat.session.offline_title") :: any,
					body = ui.t("chat.session.offline_body") :: any,
					action = {
						label = ui.t("common.retry") :: any,
						on_click = function()
							store.open(nil)
							store.open(which())
						end,
					},
					fill = true,
				}
			end
			return ui.column {
				hook = "chat.transcript",
				w_full = true,
				h_full = true,
				min_h = 0,
				pb = Dock.page_pad(),
				ui.column {
					w_full = true,
					grow = 1,
					min_h = 0,
					relative = true,
					T.Transcript {
						reply_action = if jcode then require("@app/screens/chat/swarm").actions else nil,
						on_wheel = if jcode then require("@app/screens/chat/markers").wheel else nil,
						ref = list,
						measure = function(): number
							return prefs.conversation_width:get() + 24
						end,
						side = if jcode then 32 else 20,
						fade_lead = 12,
						messages = store.messages,
						offset = offset,
						keep = shared.anchor,
						first_visible = first,
						visible_rows = if jcode then shared.visible else nil,
						visible_refresh = if jcode then require("@app/screens/chat/markers").viewport else nil,
						session = shared.shown,
						was_at_end = function(id: string): boolean?
							return if entering and entering.id == id then entering.at_end else nil
						end,
						foot = room.foot,
						foot_target = room.foot_target,
						beside = function(): number?
							return shared.pill_width_of("waiting", "window"):get()
						end,
						on_jump_width = shared.pill_teller("jump", "page"),
						draft = store.draft,
						compact = function(): boolean
							return prefs.compact_transcript:get()
						end,
						on_mention = shared.mention,
						chat_of = shared.chat_of,
						open_sender = function(chat: string, title: string)
							local s = which()
							if s then
								lanes.open(s, { kind = "side_chat", id = chat, title = title })
							end
						end,
						turn_state = TurnGlue.of(function(): any
							return store.session:get()
						end, store.messages),
						on_retry = function(message: string)
							local s = which()
							if s then
								store.retry(s, message)
							end
						end,
						on_attach = if jcode then shared.mention else shared.attach_quote,
						pictures = pictures,
						sent_pictures = sent_pictures,
						on_open_subagent = function(sub: any)
							local s = which()
							if s then
								lanes.open_subagent(s, sub)
							end
						end,
						open_link = open_link,
						link_chip = LinkChips(function(): any
							return store.session:peek()
						end),
						link_menu = LinkMenu(function(target) open_link(target, true) end, function(): any
							return store.session:peek()
						end),
						find = Find.marks(),
					},
					if first then require("@app/screens/chat/pinned_dictation")(first, list, room.foot) else nil,
					if jcode then require("@app/screens/chat/markers").rail(which, list, room.foot) else nil,
					Find.Bar(),
				},
			}
		end, { w_full = true, grow = 1, min_h = 0 }),
		lanes.Overlay(),
	}
end

return Session
