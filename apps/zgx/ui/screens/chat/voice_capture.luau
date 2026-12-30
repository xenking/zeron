-- One shortcut target per window. A live preview belongs to a mounted
-- editor, not a field name that may be reused by another card or tab.
local ds = require("@ds")
local Spinner = require("@ds/status").Spinner
local Wave = require("@ds/voice_wave").VoiceWave
local prefs = require("@app/screens/settings/prefs")
local route = require("@app/screens/shell/route")
local desktop = ui.shared("astra", {})
local meter = ui.shared("astra.voice", {})
local M = {}
local focused
local serial = 0

function M.live(source)
	return (source.voice_live == true or source.live == true) and prefs.jcode_live_voice:get()
end

function M.shortcut()
	if focused then focused.toggle() end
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

function M.bind(props, field, recording, waiting, toggle, cancel)
	serial += 1
	local key = tostring(serial)
	local ref = props.input_ref or ui.ref()
	local value = props.value
	local owner = { editor = ref, toggle = toggle, cancel = cancel, dictating = ui.computed(recording) }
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
		for i = #history, 1, -1 do table.insert(newest, history[i]) end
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
	function owner.on_focus() focused = owner end
	function owner.on_blur()
		if focused == owner then focused = nil end
		clear()
	end
	function owner.on_key(e)
		if e.key == "Escape" and (recording() or waiting()) then cancel() return true end
		return false
	end
	local change, onKey = props.on_focus_change, props.on_key
	props.input_ref = ref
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
		local partial = sample().voice_partial
		if partial == nil or partial == last or focused ~= owner then return end
		local el = ref:peek()
		if not el or (not active and partial == "") then return end
		if not active then active = ui.call_sync("jcode.voice_editor", { id = key, action = "begin" }) end
		if not active then return end
		last = partial
		ui.call_sync("jcode.voice_editor", { id = key, action = "preview",
			words = if partial == "" then "" else insertion(el, value:peek(), partial) })
	end)
	ui.on_cleanup(function()
		closed = true
		owner.on_blur()
	end)
	-- One native paste, one Undo. A late result may update only the original
	-- editor and must never pull keyboard focus back from another field.
	function owner.insert(words, manual, valid, done)
		if closed or not valid() then return end
		clear()
		local el = ref:peek()
		if not el then return end
		if manual then owner.focus() end
		if focused == owner and ui.call_sync("jcode.composing") then
			ui.after(100, function() owner.insert(words, false, valid, done) end)
			return
		end
		local text = insertion(el, value:peek(), words)
		if el:replace_selection(text) then done() end
	end
	return owner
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
			local wave = Wave { levels = p.owner.levels, phase = p.owner.phase, count = if p.long then 48 else 10 }
			return ui.row { items = "center", gap = "$space.1",
				w = if p.long then function() return math.max(76, p.owner.editor.width or 0) end else nil,
				if p.long then cancel else wave,
				if p.long then wave else cancel,
				ds.Button { id = p.finish, label = "Finish dictation", tooltip = "Finish dictation",
					size = "xs", tone = "primary", icon = true, shape = "pill", focus_on_press = false,
					on_click = p.stop, ui.div { w = 8, h = 8, rounded = 2, bg = "$zeron.primary.text" } },
			}
		end),
		ui.show(p.waiting, function() return M.spinner(p.pending, p.discard) end),
	}
end

return M
