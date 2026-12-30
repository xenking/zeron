-- A comment destination contains only identifiers. A finished recording can
-- only be inserted into its original field, even after an attachment change.
local ds = require("@ds")
local Capture = require("@app/screens/chat/voice_capture")
local destinations = ui.shared("astra.voice.comments", {})

return ui.component(function(props)
	local function target()
		local s = props.state:get()
		local t = destinations:get()[s.token]
		if not s.j then return nil end
		if (s.voice_feedback and not t) or (t and s.j.transcript and t.clip ~= s.j.transcript_id) then
			return { feedback = true, closed = true }
		end
		return t
	end
	-- A discarded or interrupted recording never produces a transcript ID.
	-- Release the old owner when this attachment next publishes idle state.
	ui.effect(function()
		local s = props.state:get()
		local t = destinations:peek()[s.token]
		if not t or not s.j or s.recording or s.j.transcribing or s.j.transcript then return end
		local nextTargets = table.clone(destinations:peek())
		nextTargets[s.token] = nil
		destinations:set(nextTargets)
	end)
	local function pending()
		local t = target()
		if not t then return false end
		for _, d in ipairs(props.state:get().j.decisions or {}) do
			if d.stamp == t.stamp and d.source == t.source and not d.blocked then return true end
		end
		return false
	end
	-- If the card has already closed, offer only discard. Never reassign
	-- comment audio to a prompt or to a different revision of the question.
	return ui.column { w_full = true,
		ui.show(function()
			local t, j = target(), props.state:get().j
			return t ~= nil and (not t.feedback or t.closed) and (j.transcript ~= nil or j.transcribing)
				and (not pending() or props.panel:get() ~= "Decision")
		end, function()
			return ui.row { w_full = true, items = "center", gap = "$space.2", px = "$space.3",
				ds.Text { function() return if pending() then "Dictated comment" elseif (target() or {}).feedback then "Feedback field closed" else "Request closed" end,
					style = "caption", tone = "secondary", grow = 1 },
				ui.show(pending, function()
					return ds.Button { "Review comment", id = "review-voice-comment", size = "sm", tone = "secondary",
						on_click = function() if pending() then props.panel:set("Decision") end end }
				end),
				ds.Button { function() return if props.state:get().j.transcribing then "Discard result" else "Discard" end,
					size = "sm", tone = "ghost", id = "discard-voice-comment",
					on_click = function()
						if target() and props.active() then Capture.discard(props.state:peek(), props.command) end
					end },
			}
		end),
	}
end)
