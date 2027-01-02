local ds = require("@ds")
local prefs = require("@app/screens/settings/prefs")
local route = require("@app/screens/shell/route")
local state = ui.shared("astra", {})
local M = {}

local providers = {
	{ value = "auto", label = "Automatic" },
	{ value = "soniox", label = "Soniox" },
	{ value = "nari", label = "Nari" },
	{ value = "elevenlabs", label = "ElevenLabs" },
	{ value = "subscription", label = "Jcode subscription" },
}

local function provider(token)
	local function update(backend, expected)
		if state:peek().token ~= token then return end
		ui.invoke("astra", { token = token, op = "voice", arg = {
			action = "settings", backend = backend, expected = expected,
		} })
	end
	if not state:peek().j.voice then update() end
	return ui.presence(function()
		local voice = state:get().j.voice
		return if voice then voice.backend else nil
	end, function(saved)
		local selection = ui.state("voice_choice." .. token, saved)
		selection:set(saved)
		return ds.Settings.Group {
			ui.show(function() return state:get().voice_live == true and (selection:get() == "auto" or selection:get() == "soniox") end, function()
				return ds.Settings.Row {
					label = "Live dictation",
					description = "Send audio to Soniox while recording. Turn off to send only after Stop.",
					control = ds.Switch { value = prefs.jcode_live_voice, label = "Live dictation" },
				}
			end),
			ds.Settings.Row {
				label = "Transcription service",
				description = function()
					if selection:get() == "subscription" then
						return "Uses the account configured on this Mac’s Jcode server. Audio is sent after Stop."
					elseif selection:get() == "auto" then
						return "Uses configured speech providers. Your subscription is never selected automatically."
					end
					return "Shared by Jcode clients on this Mac."
				end,
				control = ds.Select { name = "Transcription service", value = selection, options = providers, w = 176 },
			},
			ui.show(function() return selection:get() ~= saved end, function()
				return ds.Settings.Row {
					label = "Change service?",
					description = "This resets the voice model. Reconnect Jcode to apply the change.",
					control = ui.row { gap = "$space.2",
						ds.Button { "Cancel", id = "voice-cancel-settings", size = "sm", tone = "ghost", on_click = function() selection:set(saved) end },
						ds.Button { "Save", id = "voice-save", size = "sm",
							on_click = function() update(selection:peek(), saved) end },
					},
				}
			end),
			ui.show(function() return (state:get().j.voice or {}).superwhisper == true end, function()
				return ds.Settings.Row {
					label = "SuperWhisper",
					description = "Records independently of the microphone in chat.",
					control = ds.Text { function() return if (state:get().j.voice or {}).bridge then "Bridge available" else "Bridge not found" end, tone = "secondary" },
				}
			end),
		}
	end)
end

function M.voice()
	return ds.Settings.Page {
		title = "Voice",
		description = "Dictate into chat and feedback fields.",
		ui.presence(function() return state:get().token end, function(token)
			return ui.show(function() return state:get().j.local_voice_settings == true end,
				function() return provider(token) end,
				function() return ds.Settings.Group { ds.Settings.Row {
					label = "Transcription service",
					description = "Connect to Jcode on this Mac to change its voice settings.",
				} } end)
		end),
		ui.show(function() return state:get().j.error ~= nil or state:get().notice ~= "" end, function()
			return ds.Text { function() return state:get().j.error or state:get().notice end, tone = "danger", wrap = true }
		end),
	}
end

local function diagnostics()
	local enabled = ui.state("jcode.diagnostics", (state:peek().diagnostics or {}).enabled == true)
	local function apply(action, value)
		ui.invoke("astra", { token = state:peek().token, op = "diagnostics", arg = { action = action, value = value } })
	end
	ui.effect(function()
		local status = state:get().diagnostics or {}
		if not status.busy then enabled:set(status.enabled == true) end
	end)
	return ds.Settings.Group {
		ds.Settings.Row {
			label = "Local diagnostics",
			description = "Events and timings only. Up to 512 KB on this Mac.",
			control = ui.show(function() return (state:get().diagnostics or {}).ready == true end, function()
				return ui.row { gap = "$space.2", items = "center",
					ds.Button { "Show in Finder", size = "sm", tone = "ghost", on_click = function() apply("show") end },
					ds.Button { "Clear", id = "clear-diagnostics", size = "sm", tone = "ghost", on_click = function() apply("clear") end },
					ds.Switch { value = enabled, label = "Local diagnostics", on_change = function(on) apply("enabled", on) end },
				}
			end, function() return ds.Text { "Unavailable", tone = "secondary" } end),
		},
		ui.show(function()
			local status = state:get().diagnostics or {}
			return status.ready and status.error
		end, function()
			return ds.Text { "Couldn’t update the local log.", tone = "danger" }
		end),
	}
end

function M.workspace()
	local function toggle(label, value)
		return ds.Settings.Row { label = label, control = ds.Switch { value = value, label = label } }
	end
	local function entry(label, target)
		return ds.Settings.Row { label = label, on_click = function()
			route.leave_settings()
			require("@app/screens/shell/jcode").show(target)
		end }
	end
	return ds.Settings.Page { title = "Jcode",
		ds.Settings.Group {
			toggle("Clean chat by default", prefs.clean_chat),
			toggle("Compact transcript", prefs.compact_transcript),
			toggle("User message rail", require("@app/screens/chat/markers").rail_visible),
			toggle("Close panel with last tab", prefs.close_panel_with_last_tab),
		},
		ds.Settings.Group {
			ui.column { w_full = true,
				toggle(ui.t("settings.notifications.sounds.label"), prefs.sounds),
				ui.show(prefs.sounds, function()
					return ui.column { w_full = true,
						ds.Settings.Rule(),
						toggle(ui.t("settings.notifications.sound_done.label"), prefs.sound("done")),
						ds.Settings.Rule(),
						toggle(ui.t("settings.notifications.sound_request.label"), prefs.sound("request")),
						ds.Settings.Rule(),
						toggle(ui.t("settings.notifications.sound_attention.label"), prefs.sound("attention")),
					}
				end),
			},
		},
		ds.Settings.Section { title = "Composer",
			ds.Settings.Group {
				ds.Settings.Row {
					label = "Send message with",
					description = function()
						return if prefs.send_with:get() == "mod_enter" then "Enter inserts a new line." else "Shift-Enter inserts a new line."
					end,
					control = ds.Select { value = prefs.send_with, name = "Send message with", w = 148, options = prefs.SEND_WITH },
				},
				ds.Settings.Row {
					label = "Send during a turn",
					description = function()
						local mode = prefs.delivery:get()
						if mode == "steer" then return "Guide the next step without stopping work in progress." end
						if mode == "interrupt" then return "Stop the current turn and send the new message immediately." end
						return "Wait for the agent to finish, then send each message in order."
					end,
					control = ds.Select { value = prefs.delivery, name = "Send during a turn", w = 148, options = prefs.delivery_options },
				},
				toggle("Escape stops the current response", prefs.escape_stops),
			},
		},
		ds.Settings.Section { title = "Connection",
			ds.Settings.Group {
				entry("Hosts", "Hosts"),
				entry("Accounts & limits", "Routing"),
				entry("Models", "Models"),
			},
		},
		ds.Settings.Section { title = "Workspace",
			ds.Settings.Group {
				entry("Skills", "Skills"), entry("Tools and MCP", "Tools"),
				entry("Usage", "Usage"), entry("Cache", "Cache"),
			},
		},
		ds.Settings.Section { title = "Diagnostics", diagnostics() },
	}
end

return M
