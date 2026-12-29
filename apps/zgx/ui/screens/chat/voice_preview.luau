-- A comment destination contains only identifiers. A finished recording can
-- only be inserted into its original field, even after an attachment change.
local ds = require("@ds")
local destinations = ui.shared("astra.voice.comments", {})

return ui.component(function(props)
	local function target()
		local s = props.state:get()
		local t = destinations:get()[s.token]
		if not t or not s.j then return nil end
		if s.j.transcript and t.clip ~= s.j.transcript_id then return nil end
		return t
	end
	local function scope()
		local s = props.state:get()
		if not s.j or not (s.j.transcribing or s.j.transcript) then return nil end
		if props.panel and target() then return nil end
		if not props.panel and not props.active() then return nil end
		return s.token .. "." .. tostring(s.j.transcript_id or 0)
	end
	local inline = ui.presence(scope, function(key)
		local function active() return key == scope() and props.active() end
		local offset = ui.shared("astra.voice.offset." .. key, 0)
		local expanded = ui.shared("astra.voice.expanded." .. key, true)
		local function words() return props.state:get().j.transcript or "" end
		local function insert()
			if not active() or words() == "" then return end
			local draft = props.text:peek()
			local space = if draft ~= "" and not string.match(draft, "%s$") then " " else ""
			props.text:set(draft .. space .. words())
			props.command("dismiss_transcript")
		end
		local function preview()
			local function content()
				return ds.Text { words, wrap = true, selectable = true, style = "body", w_full = true }
			end
			return ui.column { w_full = true, gap = "$space.2",
				ui.row { w_full = true, items = "center", gap = "$space.1",
					ds.Icon { name = "microphone", size = 14 },
					ds.Text { "Dictation", tone = "secondary", style = "caption", grow = 1 },
					ui.show(function() return #words() > 180 or string.find(words(), "\n") ~= nil end, function()
						return ds.IconButton { id = "voice-expand", size = "sm", tone = "quiet",
							icon = function() return if expanded:get() then "alt-arrow-up" else "alt-arrow-down" end,
							label = function() return if expanded:get() then "Collapse dictation" else "Expand dictation" end,
							on_click = function() expanded:set(not expanded:peek()) end }
					end),
					ds.Button { if props.panel then "Insert" else "Insert into comment", id = "voice-append",
						size = "sm", tone = "secondary", on_click = insert },
					ds.IconButton { icon = "close", id = "voice-discard", label = "Discard dictation",
						tooltip = "Discard dictation", size = "sm", tone = "quiet",
						on_click = function() if active() then props.command("dismiss_transcript") end end },
				},
				ui.show(expanded, function()
					return ui.scroll { id = "voice-preview", offset = offset, w_full = true, max_h = 152, content() }
				end),
			}
		end
		return ui.column { w_full = true, px = "$space.4", pt = "$space.3", gap = "$space.3",
			ui.show(function() return words() ~= "" end, preview, function()
				return ui.row { w_full = true, items = "center", gap = "$space.2",
					ds.Text { "Transcribing…", tone = "secondary", style = "caption", grow = 1 },
					ds.Button { "Discard result", id = "voice-discard-pending", size = "sm", tone = "ghost",
						tooltip = "The voice provider may still process the sent audio.",
						on_click = function() if active() then props.command("dismiss_transcript") end end },
				}
			end),
			ui.div { w_full = true, h = 1, bg = "$zeron.composer.edge" },
		}
	end)
	if not props.panel then return inline end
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
	return ui.column { w_full = true, inline,
		ui.show(function()
			local t, j = target(), props.state:get().j
			return t ~= nil and (j.transcript ~= nil or (j.transcribing and (not t.feedback or t.closed)))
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
						if target() and props.active() then props.command("dismiss_transcript") end
					end },
			}
		end),
	}
end)
