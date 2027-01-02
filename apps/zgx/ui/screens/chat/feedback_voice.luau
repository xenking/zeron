-- One native Jcode recorder, shared with the composer. Bind a result to
-- this mounted field and this attachment. A late clip cannot become a
-- prompt, another answer or an action on an agent-authored card.
local ds = require("@ds")
local desktop = ui.shared("astra", {})
local destinations = ui.shared("astra.voice.comments", {})
local Capture = require("@app/screens/chat/voice_capture")
local sensitiveTerms = require("@app/screens/chat/sensitive_terms")
local Media = require("@app/screens/chat/feedback_media")
local M = {}
local serial = 0

local function dispatch(token, op, arg)
	if desktop:peek().token == token then
		ui.invoke("astra", { token = token, op = op, arg = arg })
	end
end

function M.sensitive(label)
	local key = string.lower(tostring(label or ""))
	for _, part in ipairs({ "password", "passcode", "passphrase", "secret", "private key", "api key",
		"api_key", "api-key", "apikey", "credential", "access token", "access_token", "authorization" }) do
		if string.find(key, part, 1, true) then return true end
	end
	if string.find(key, "token", 1, true) then
		-- Allow only counter names. Any other text in the binding, label
		-- or hint keeps the field private.
		local rest = string.gsub(key, "[_%s]+", " ")
		rest = string.gsub(rest, "max tokens", "")
		rest = string.gsub(rest, "token count", "")
		return string.find(rest, "%S") ~= nil
	end
	if not string.find(key, "[\208\209]") then return false end
	-- Luau's lower is ASCII-only. Match whole words so token counts and project keys stay editable by voice.
	key = string.gsub(key, utf8.charpattern, function(ch)
		local cp = utf8.codepoint(ch)
		if cp >= 0x0410 and cp <= 0x042F then return utf8.char(cp + 32) end
		if cp == 0x0401 or cp == 0x0451 then return utf8.char(0x0435) end
		if (cp >= 0x0430 and cp <= 0x044F) or string.match(ch, "%w") then return ch end
		return " "
	end)
	key = " " .. string.gsub(key, " +", " ") .. " "
	for _, part in ipairs(sensitiveTerms) do
		if string.find(key, " " .. part .. " ", 1, true) then return true end
	end
	return false
end

function M.pending(id)
	local s = desktop:get()
	local t = s.token and destinations:get()[s.token]
	return t and t.feedback == id and (s.recording or s.j.transcribing or s.j.transcript ~= nil) or false
end

local function button(p)
	local id = tostring(p.slot)
	serial += 1
	local instance = serial
	local owner, binding
	local function field(s)
		local t = s.token and destinations:get()[s.token]
		if not t or t.closed or t.cancelled or t.feedback ~= id or t.instance ~= instance or not s.j then return end
		if s.j.transcript and t.clip ~= s.j.transcript_id then return end
		return t
	end
	local function supported(s)
		if not s.j or not s.j.online or not s.token or s.managed or s.j.read_only then return false end
		if s.rig_voice and s.rig_voice.clip then return false end
		if p.disabled == true or (type(p.disabled) == "function" and p.disabled()) then return false end
		return table.find(s.j.capabilities or {}, "transcribe_v1") ~= nil
	end
	local function assign(owner, value)
		local nextTargets = table.clone(destinations:peek())
		nextTargets[owner] = value
		destinations:set(nextTargets)
	end
	local function start()
		local s = desktop:peek()
		if not supported(s) or s.recording or s.j.transcribing or s.j.transcript then return end
		local context = p.context or {}
		binding.focus()
		owner = s.token
		assign(s.token, { feedback = id, instance = instance, clip = (s.j.transcript_id or 0) + 1,
			decision = context.decision, source = context.source })
		dispatch(s.token, "voice", { action = "record", field = id, editor = binding.key, live = Capture.live(s), decision = context.decision,
			source = context.source, queue = context.queue })
	end
	local function stop(action)
		local s = desktop:peek()
		local t = field(s)
		if not t then return end
		if action == "cancel" and s.j.transcribing then
			local discarding = table.clone(t)
			discarding.cancelled = true
			assign(s.token, discarding)
			dispatch(s.token, "voice", { action = "cancel", field = id })
			return
		end
		if not s.recording then return end
		dispatch(s.token, "voice", { action = action, field = id })
		if action == "cancel" then assign(s.token, nil) end
	end
	ui.on_cleanup(function()
		local s = desktop:peek()
		if s.recording and field(s) then stop("cancel") return end
		-- A closed field still owns any result in flight. Offer discard in the
		-- original chat, even before the transcription finishes.
		local t = owner and destinations:peek()[owner]
		if t and t.instance == instance then
			local closed = table.clone(t)
			closed.closed = true
			assign(owner, closed)
		end
	end)
	local function recording()
		local s = desktop:get()
		return s.recording == true and field(s) ~= nil
	end
	local function waiting()
		local s = desktop:get()
		return field(s) ~= nil and s.j.transcribing == true
	end
	local function enabled()
		local s = desktop:get()
		return supported(s) and not s.recording and not s.j.transcript and not s.j.transcribing
	end
	local function discard() stop("cancel") end
	local function finish() stop("finish") end
	binding = Capture.bind(p.props, id, recording, waiting, function()
		if recording() then finish() else start() end
	end, discard)
	local consumed
	ui.effect(function()
		local s = desktop:get()
		local t = field(s)
		if not t or not supported(s) or not s.j.transcript or consumed == t.clip then return end
		consumed = t.clip
		binding.insert(s.j.transcript, function()
			local now = desktop:peek()
			return now.token == s.token and field(now) and supported(now) and now.j.transcript_id == t.clip
		end, function()
			dispatch(s.token, "command", { kind = "dismiss_transcript" })
		end)
	end)
	return Capture.controls {
		owner = binding, recording = recording, waiting = waiting, enabled = enabled,
		mic = "dictate-" .. id, finish = "finish-" .. id, cancel = "cancel-" .. id, pending = "discard-" .. id,
		label = "Dictate feedback", tooltip = function()
			return if Capture.live(desktop:get()) then "Dictate live with Soniox" else "Dictate into this field"
		end,
		start = start, stop = finish, discard = discard,
	}, Capture.recovery(id, binding.key, enabled, start)
end

function M.prepare(props, slot, multiline, disabled, context)
	if multiline then props.dictation = false end
	local recovery
	if not (context and context.sensitive) then
		Media.prepare(props, props.reply, multiline, disabled or props.disabled)
		props.trailing, recovery = button { props = props, slot = slot, disabled = disabled or props.disabled, context = context }
	end
	return recovery
end

function M.field(props, slot, multiline, disabled, context)
	local recovery = M.prepare(props, slot, multiline, disabled, context)
	-- In a compact row it is the column that shares space with the action
	-- buttons. The inner editor must fit the column, even below its default width.
	local grow = props.grow
	if recovery and grow then
		props.grow = nil
		props.w_full = true
	end
	local input = if multiline or props.media then ds.TextArea(props) else ds.TextField(props)
	return if recovery then ui.column {
		w_full = if grow then nil else true, min_w = 0, grow = grow, basis = if grow then 0 else nil,
		input, recovery,
	} else input
end

-- Core can be displaying a different seat or a managed attachment. Require
-- a deliberate choice of a personal voice service for every such recording.
function M.role(prompt, answer, props)
	props.dictation = false
	local owner = desktop:peek().token
	serial += 1
	local field = "role-" .. tostring(serial)
	local choosing = ui.use_state(false)
	local function view()
		local s = desktop:get()
		local v = s.rig_voice
		if s.token == owner and v and (v.prompt == prompt.id or (prompt.mail and v.prompt == "mail")) then return v end
		return {}
	end
	local function pending()
		return view().clip ~= nil
	end
	if prompt.input == "Model ID" or M.sensitive(prompt.input) then return ds.TextArea(props), pending end
	local binding
	local function act(action, source)
		local clip = view().clip
		if clip and clip.field ~= field then return end
		dispatch(owner, "rig_voice", { action = action, field = field, editor = binding.key, source = source and source.token,
			live = source and Capture.live(source), prompt = prompt.id, clip = clip and clip.id })
	end
	ui.on_cleanup(function()
		if pending() then act("cancel") end
	end)
	local function recording()
		local clip = view().clip
		return clip and clip.field == field and clip.status == "recording"
	end
	local function busy()
		local s = desktop:get()
		return s.recording or (s.j and (s.j.transcribing or s.j.transcript ~= nil))
	end
	local function waiting()
		local clip = view().clip
		return clip and clip.field == field and clip.status == "waiting"
	end
	local function discard() act("cancel") end
	local function finish() act("finish") end
	local function choose() if not pending() then choosing:toggle() end end
	Media.prepare(props, props.reply, true, props.disabled)
	binding = Capture.bind(props, field, recording, waiting, function()
		if recording() then finish() else choose() end
	end, discard)
	props.trailing = Capture.controls {
		owner = binding, recording = recording, waiting = waiting, enabled = function() return not pending() end,
		mic = "role-voice-choose", finish = "role-voice-finish", cancel = "role-voice-cancel", pending = "role-voice-cancel",
		label = "Choose dictation host", start = choose, stop = finish, discard = discard,
	}
	local consumed
	ui.effect(function()
		local clip = view().clip
		if not clip or clip.field ~= field or clip.status ~= "ready" or clip.id == consumed or not clip.text then return end
		consumed = clip.id
		binding.insert(clip.text, function()
			local now = view().clip
			return now and now.field == field and now.id == clip.id and now.status == "ready"
		end, function() act("dismiss") end)
	end)
	return ui.column { w_full = true, gap = "$space.1",
		ds.TextArea(props),
		Capture.recovery(field, binding.key, function() return not choosing:get() and not pending() end, choose, "Choose host"),
		ui.show(pending, function()
			return ds.Text { function()
				local clip = view().clip
				if not clip then return "" end
				return (if recording() then "Recording · " else "Transcribing · ") .. clip.source
			end, style = "caption", tone = "secondary", w_full = true, truncate = true }
		end),
		ui.show(function() return choosing:get() and not pending() end, function()
			local function sources() return view().sources or {} end
			return ui.column { w_full = true, gap = "$space.1",
				ds.Text { function()
					if busy() then return "Finish or discard the current dictation first." end
					if #sources() == 0 then return "Connect a personal Jcode tab with Voice enabled, then return here." end
					return "Choose a personal Jcode host."
				end, style = "caption", tone = "secondary", w_full = true, wrap = true },
				ui.show(function() return not busy() end, function()
					return ui.each(ui.computed(sources), function(source)
						return ds.Button { function() return (if Capture.live(source) then "Live via " else "Record via ") .. source.name end, id = "role-source-" .. source.token,
							size = "sm", tone = "secondary", w_full = true,
							on_click = function()
								if busy() or pending() then return end
								choosing:set(false)
								binding.focus()
								act("record", source)
							end }
					end, { key = function(source) return source.token end, w_full = true, gap = "$space.1" })
				end),
			}
		end),
	}, pending
end

return M
