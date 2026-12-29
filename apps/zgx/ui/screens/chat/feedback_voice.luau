-- One native Jcode recorder, shared with the composer. Bind a result to
-- this mounted field and this attachment. A late clip cannot become a
-- prompt, another answer or an action on an agent-authored card.
local ds = require("@ds")
local desktop = ui.shared("astra", {})
local destinations = ui.shared("astra.voice.comments", {})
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
		"api_key", "api-key", "apikey", "credential", "access token", "access_token", "authorization", "token" }) do
		if string.find(key, part, 1, true) then return true end
	end
	return false
end

function M.pending(id)
	local s = desktop:get()
	local t = s.token and destinations:get()[s.token]
	return t and t.feedback == id and (s.recording or s.j.transcribing or s.j.transcript ~= nil) or false
end

M.button = ui.component(function(p)
	local id = tostring(p.slot)
	serial += 1
	local instance = serial
	local owner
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
		owner = s.token
		assign(s.token, { feedback = id, instance = instance, clip = (s.j.transcript_id or 0) + 1,
			decision = context.decision, source = context.source })
		dispatch(s.token, "voice", { action = "record", field = id, decision = context.decision,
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
	local consumed = nil
	ui.effect(function()
		local s = desktop:get()
		local t = field(s)
		if not t or not supported(s) or not s.j.transcript or consumed == t.clip then return end
		consumed = t.clip
		local original = p.value:peek() or ""
		local space = if original == "" or string.match(original, "%s$") then "" else " "
		local nextValue = original .. space .. s.j.transcript
		p.value:set(nextValue)
		if p.on_change then p.on_change(nextValue) end
		dispatch(s.token, "command", { kind = "dismiss_transcript" })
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
	return ui.row {
		items = "center", gap = "$space.1", shrink = 0,
		ui.show(enabled, function()
			return ds.IconButton { id = "dictate-" .. id, icon = "microphone", label = "Dictate feedback",
				tooltip = "Dictate into this field", w = 20, h = 20, size = "sm", tone = "quiet", on_click = start }
		end),
		ui.show(recording, function()
			return ui.row { items = "center", gap = "$space.1",
				ds.IconButton { id = "finish-" .. id, icon = "check", label = "Finish dictation",
					tooltip = "Finish and insert", w = 20, h = 20, size = "sm", tone = "quiet", on_click = function() stop("finish") end },
				ds.IconButton { id = "cancel-" .. id, icon = "close", label = "Cancel dictation",
					tooltip = "Discard recording", w = 20, h = 20, size = "sm", tone = "quiet", on_click = function() stop("cancel") end },
			}
		end),
		ui.show(waiting, function()
			return ui.row { items = "center", gap = "$space.1",
				ds.Text { "…", style = "caption", tone = "secondary" },
				ds.IconButton { id = "discard-" .. id, icon = "close", label = "Discard result",
					tooltip = "Discard result. The voice provider may still process the sent audio.",
					w = 20, h = 20, size = "sm", tone = "quiet", on_click = function() stop("cancel") end },
			}
		end),
	}
end)

function M.field(props, slot, multiline, disabled, context)
	local field = if multiline then ds.TextArea else ds.TextField
	if multiline then props.dictation = false end
	props.trailing = M.button { slot = slot, value = props.value, disabled = disabled or props.disabled, context = context }
	return field(props)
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
	local function act(action, source)
		local clip = view().clip
		if clip and clip.field ~= field then return end
		dispatch(owner, "rig_voice", { action = action, field = field, source = source, prompt = prompt.id, clip = clip and clip.id })
	end
	local consumed
	ui.effect(function()
		local clip = view().clip
		if not clip or clip.field ~= field or clip.status ~= "ready" or clip.id == consumed or not clip.text then return end
		consumed = clip.id
		local original = answer:peek()
		local space = if original == "" or string.match(original, "%s$") then "" else " "
		answer:set(original .. space .. clip.text)
		act("dismiss")
	end)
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
	local function control(id, icon, label, click)
		return ds.IconButton { id = "role-voice-" .. id, icon = icon, label = label,
			tooltip = label, tone = "quiet", size = "sm", w = 20, h = 20, on_click = click }
	end
	props.trailing = ui.row { items = "center", gap = "$space.1",
		ui.show(function() return not pending() end, function()
			return control("choose", "microphone", "Choose dictation host", function() choosing:toggle() end)
		end),
		ui.show(recording, function()
			return control("finish", "check", "Finish and insert", function() act("finish") end)
		end),
		ui.show(function() local clip = view().clip return clip and clip.field == field end, function()
			return ds.IconButton { id = "role-voice-cancel", icon = "close", tone = "quiet", size = "sm", w = 20, h = 20,
				label = function() return if recording() then "Cancel dictation" else "Discard result" end,
				tooltip = function() return if recording() then "Cancel dictation" else "Discard result. The voice provider may still process the sent audio." end,
				on_click = function() act("cancel") end }
		end),
	}
	return ui.column { w_full = true, gap = "$space.1",
		ds.TextArea(props),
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
					return "Finish sends audio to the selected host for transcription. Review the text before confirming."
				end, style = "caption", tone = "secondary", w_full = true, wrap = true },
				ui.show(function() return not busy() end, function()
					return ui.each(ui.computed(sources), function(source)
						return ds.Button { "Record via " .. source.name, id = "role-source-" .. source.token,
							size = "sm", tone = "secondary", w_full = true,
							on_click = function()
								if busy() or pending() then return end
								choosing:set(false)
								act("record", source.token)
							end }
					end, { key = function(source) return source.token end, w_full = true, gap = "$space.1" })
				end),
			}
		end),
	}, pending
end

return M
