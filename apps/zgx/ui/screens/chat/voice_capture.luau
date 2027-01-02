-- One shortcut target per window. A live preview belongs to a mounted
-- editor, not a field name that may be reused by another card or tab.
local ds = require("@ds")
local Spinner = require("@ds/status").Spinner
local Wave = require("@ds/voice_wave")
local prefs = require("@app/screens/settings/prefs")
local route = require("@app/screens/shell/route")
local desktop = ui.shared("astra", {})
local meter = ui.shared("astra.voice", {})
local destinations = ui.shared("astra.voice.comments", {})
local BARS = 8
local M = {}
local focused
local serial = 0
-- Keep only the sequence number until the host acknowledges the edit. An
-- editor can remount while it is still seeing the same final transcript.
local delivered = {}

function M.live(source)
	return (source.voice_live == true or source.live == true) and prefs.jcode_live_voice:get()
end

function M.in_prompt(s)
	return not s.voice_feedback and not destinations:get()[s.token] and not (s.rig_voice and s.rig_voice.clip)
end

function M.shortcut()
	if focused then focused.toggle() end
end

function M.discard(s, command)
	-- Stop a queued final snapshot from winning a race with Cancel.
	delivered[s.token] = (s.j.transcript_id or 0) + (if s.j.transcript then 0 else 1)
	command("dismiss_transcript")
end

local function insertion(el, value, words)
	local left, right = el:selection_bytes()
	if not left or not right then return words end
	local before = string.sub(value, 1, math.min(left, right))
	local after = string.sub(value, math.max(left, right) + 1)
	local lead = if before == "" or string.match(before, "[%s%(%[{]$") or string.match(words, "^[%s%p]") then "" else " "
	local tail = if after == "" or string.match(after, "^[%s%p]") or string.match(words, "%s$") then "" else " "
	return lead .. words .. tail
end

-- The anchor stays inside the controls. When the caret reaches the edge
-- or the user focuses a different field, the bars stay next to Stop.
local function indicator(owner, moved)
	local anchor = ui.ref()
	local width = BARS * (Wave.BAR + Wave.GAP) - Wave.GAP
	local position = ui.computed(function()
		moved:get()
		owner.preview:get()
		local input, origin = owner.editor:get(), anchor:get()
		if focused ~= owner or owner.phase:get() == "limit" or not input or not origin then return nil end
		local w, h = owner.editor.width or 0, owner.editor.height or 0
		if (anchor.width or 0) < width or w < width or h == 0 then return nil end
		local edge = ui.call_sync("jcode.voice_caret")
		if not edge or not input.x or not input.y or not origin.x or not origin.y then return nil end
		local x = edge.x + 6
		if x < 0 or x > math.max(w - width, origin.x - input.x) or edge.y < 0 or edge.y > h then return nil end
		return { x = input.x + x - origin.x, y = input.y + edge.y - Wave.H / 2 - origin.y }
	end)
	return ui.div { relative = true, ref = anchor, w = width, h = Wave.H, shrink = 0,
		pointer_events = "none", aria_hidden = true,
		ui.row { absolute = true,
			left = function() local p = position:get() return if p then p.x else 0 end,
			top = function() local p = position:get() return if p then p.y else 0 end,
			Wave.VoiceWave { levels = owner.levels, phase = owner.phase, count = BARS },
		},
	}
end

function M.bind(props, field, recording, waiting, toggle, cancel)
	serial += 1
	local key = tostring(serial)
	local ref = props.input_ref or ui.ref()
	local value = props.value
	local owner = { key = key, editor = ref, toggle = toggle, cancel = cancel, dictating = ui.computed(recording) }
	local moved = ui.use_state(0)
	owner.preview = ui.use_state(0)
	function owner.on_caret()
		if owner.dictating:peek() then moved:set(moved:peek() + 1) end
	end
	function owner.wave() return indicator(owner, moved) end
	local active, closed, last = false, false, nil
	local function sample()
		local v = meter:get()
		if v.token == desktop:get().token and v.field == field then return v end
		return {}
	end
	owner.phase = ui.computed(function() return if sample().limit then "limit" else "recording" end)
	owner.levels = ui.computed(function()
		local history = sample().voice_levels or {}
		local newest = {}
		for i = #history, math.max(1, #history - BARS + 1), -1 do table.insert(newest, history[i]) end
		return newest
	end)
	local function clear()
		if active then ui.call_sync("jcode.voice_editor", { id = key, action = "end" }) end
		active, last = false, nil
	end
	function owner.focus()
		local el = ref:peek()
		if el then el:focus({ scroll = false }) end
	end
	function owner.on_focus()
		focused = owner
		owner.on_caret()
	end
	function owner.on_blur()
		if focused == owner then focused = nil end
		clear()
		owner.on_caret()
	end
	function owner.on_key(e)
		if e.key == "Escape" and (recording() or waiting()) then cancel() return true end
		return false
	end
	local change, onKey = props.on_focus_change, props.on_key
	props.input_ref = ref
	props.voice_caret = owner.on_caret
	if type(props.placeholder) == "string" then
		local hint = props.placeholder
		props.name = props.name or hint
		props.placeholder = function() return if recording() then "" else hint end
	end
	props.on_focus_change = function(here)
		if here then owner.on_focus() else owner.on_blur() end
		if change then change(here) end
	end
	props.on_key = function(e)
		if owner.on_key(e) then return true end
		return if onKey then onKey(e) else false
	end
	ui.effect(function()
		if not recording() then
			if not waiting() then clear() end
			return
		end
		-- Settings hides mounted editors, including the only visible stop button.
		if route.current:get().name == "settings" then cancel() return end
		moved:get()
		local partial = sample().voice_partial
		if partial == nil or focused ~= owner then return end
		if partial == last and (partial == "" or ui.call_sync("jcode.composing")) then return end
		local el = ref:peek()
		if not el or (not active and partial == "") then return end
		if not active then active = ui.call_sync("jcode.voice_editor", { id = key, action = "begin" }) end
		if not active then return end
		last = partial
		ui.call_sync("jcode.voice_editor", { id = key, action = "preview",
			words = if partial == "" then "" else insertion(el, value:peek(), partial) })
		owner.preview:set(owner.preview:peek() + 1)
	end)
	ui.on_cleanup(function()
		closed = true
		owner.on_blur()
	end)
	-- One native paste, one Undo. A late result may update only the original
	-- editor and must never pull keyboard focus back from another field.
	function owner.insert(words, valid, done)
		if closed or not valid() then return end
		clear()
		local el = ref:peek()
		if not el then return end
		if focused == owner and ui.call_sync("jcode.composing") then
			ui.after(100, function() owner.insert(words, valid, done) end)
			return
		end
		local text = insertion(el, value:peek(), words)
		if el:replace_selection(text) then done() end
	end
	function owner.receive(eligible, command)
		local pending
		ui.effect(function()
			local s = desktop:get()
			if not s.j or not s.token then return end
			if not s.j.transcript then
				if not s.j.transcribing then delivered[s.token] = nil end
				pending = nil
				return
			end
			local clip = s.j.transcript_id or 0
			local function valid()
				local current = desktop:get()
				return current.token == s.token and current.j and current.j.transcript == s.j.transcript
					and (current.j.transcript_id or 0) == clip and delivered[s.token] ~= clip and eligible()
			end
			if not valid() or not ref:get() then pending = nil return end
			if pending and pending.token == s.token and pending.clip == clip then return end
			local attempt = { token = s.token, clip = clip }
			pending = attempt
			-- Let the original draft and selection settle on a tab change.
			ui.after(0, function()
				owner.insert(s.j.transcript, function() return pending == attempt and valid() end, function()
					delivered[s.token] = clip
					command("dismiss_transcript")
				end)
			end)
		end)
	end
	return owner
end

-- A retry starts a fresh capture. Never resubmit an old clip or transfer
-- the action to a remounted feedback editor with a reused field name.
function M.recovery(field, editor, enabled, retry, label)
	local function issue()
		local s = desktop:get()
		local failure = s.voice_failure
		if not failure or failure.field ~= field or failure.editor ~= editor then return nil end
		if s.recording or s.j.transcribing or s.j.transcript or (s.rig_voice and s.rig_voice.clip) then return nil end
		if enabled() then return failure.message end
		return nil
	end
	return ui.presence(function() return if issue() then desktop:get().token else nil end, function(token)
		return ui.row { w_full = true, gap = "$space.2", items = "center",
			px = if field == "" then "$space.4" else "$space.2", py = "$space.2", role = "alert",
			ds.Text { function() return issue() or "" end, style = "caption", tone = "danger", grow = 1, min_w = 0, wrap = true },
			ds.Button { label or "Record again", id = "voice-retry-" .. (if field == "" then "draft" else field),
				size = "sm", tone = "secondary", focus_on_press = false, on_click = function()
					if token == desktop:peek().token and issue() then retry() end
				end },
			ds.IconButton { icon = "close", label = "Dismiss dictation error", size = "sm", tone = "quiet",
				focus_on_press = false, on_click = function()
					if token == desktop:peek().token and issue() then
						ui.invoke("astra", { token = token, op = "dismiss_voice_error", arg = { field = field, editor = editor } })
					end
				end },
		}
	end, { w_full = true })
end

function M.spinner(id, discard)
	return ui.row { role = "status", label = "Transcribing…", items = "center", gap = "$space.1",
		ds.IconButton { id = id, label = "Discard result", tooltip = "Discard result", icon = "close",
			focus_on_press = false, tone = "quiet", size = "sm", w = 20, h = 20, on_click = discard },
		ui.div { w = 20, h = 20, items = "center", justify = "center", Spinner { size = 14, ink = "$text.secondary" } },
	}
end

function M.controls(p)
	local function icon(id, name, label, click, tooltip)
		return ds.IconButton { id = id, icon = name, label = label, tooltip = tooltip or label,
			focus_on_press = false, size = "sm", w = 20, h = 20, tone = "quiet", on_click = click }
	end
	return ui.row { items = "center", gap = "$space.1", shrink = 0,
		ui.show(p.enabled, function()
			return icon(p.mic, "microphone", p.label, p.start, p.tooltip)
		end),
		ui.show(p.recording, function()
			local cancel = icon(p.cancel, "close", "Cancel dictation", p.discard)
			return ui.row { items = "center", gap = "$space.1",
				p.owner.wave(), cancel,
				ds.Button { id = p.finish, label = "Finish dictation", tooltip = "Finish dictation",
					size = "xs", tone = "primary", icon = true, shape = "pill", focus_on_press = false,
					on_click = p.stop, ui.div { w = 8, h = 8, rounded = 2, bg = "$zeron.primary.text" } },
			}
		end),
		ui.show(p.waiting, function() return M.spinner(p.pending, p.discard) end),
	}
end

return M
