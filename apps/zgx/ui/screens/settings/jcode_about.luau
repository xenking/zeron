local ds = require("@ds")
local route = require("@app/screens/shell/route")
local state = ui.shared("astra", {})
local build = ui.shared("jcode.build", {}):peek()
local desktop = ui.shared("jcode.desktop_build", "")
local checking = ui.state("jcode.checking_desktop", false)

-- Both the application menu and Settings use the same check. The Mac
-- updater owns its preferences, verification and installation prompt.
local function check()
	if desktop:peek() == "" or checking:peek() then return end
	checking:set(true)
	ui.call("jcode.check_updates", {}):after(function(result)
		checking:set(false)
		if result == "started" then return end
		ds.toast.show { title = if result == "unpublished" then "No desktop release is published yet."
			else "An update check is already in progress." }
	end, function()
		checking:set(false)
		ds.toast.show { title = "Couldn’t check for desktop updates.", tone = "danger" }
	end)
end

local function desktop_updates()
	local automatic = ui.use_state(ui.call_sync("jcode.automatic_updates"))
	return ds.Settings.Group {
		ds.Settings.Row {
			label = "Desktop updates",
			description = "Stable releases from GitHub. You choose when to install and restart.",
			control = ds.Button {
				function() return if checking:get() then "Checking…" else "Check for Updates…" end,
				id = "desktop-update-check", size = "sm", tone = "secondary",
				disabled = function() return checking:get() end, on_click = check,
			},
		},
		ds.Settings.Row {
			label = "Check automatically",
			description = "Check once a day while Zeron Jcode is open.",
			control = ds.Switch {
				label = "Check automatically", value = automatic,
				on_change = function(on) automatic:set(ui.call_sync("jcode.automatic_updates", on)) end,
			},
		},
	}
end

-- Hello can carry arbitrary peer labels. Only display recognized version fields.
local function version(j)
	local name, number = string.match(j.server or "", "^([%a%-]+)/(%d+%.%d+%.%d+)$")
	if number and #number <= 24 then
		if name == "jcode-harness-api-bridge" then return "Jcode API bridge " .. number, "Bridge" end
		if name == "jcode" then return "Jcode Server " .. number, "Server" end
	end
	return "Jcode Server", "Reported"
end

local function revision(value)
	if value and (#value == 9 or #value == 10 or #value == 40) and string.match(value, "^%x+$") then
		return string.lower(value)
	end
	return nil
end

-- The SDK negotiates a single protocol and checks Pong before publishing online.
-- A different source revision can still speak that protocol.
local function compare(j)
	local server = revision(j.revision)
	local sdk = revision(build.revision)
	if not server or not sdk then return "Revision comparison unavailable." end
	if server == string.sub(sdk, 1, #server) then
		local _, component = version(j)
		return component .. " revision matches the SDK."
	end
	return "Revisions differ. The protocol works, but some features may be unavailable."
end

local function connection()
	local checked = ui.use_state(nil)
	local function review()
		local s = state:peek()
		if not s.j.online then return end
		checked:set({
			token = s.token, revision = s.j.revision,
			text = compare(s.j) .. " Checked locally at " .. os.date("%H:%M:%S") .. ".",
		})
	end
	local function result()
		local s, last = state:get(), checked:get()
		if last and s.j.online and last.token == s.token and last.revision == s.j.revision then
			return last.text
		end
		return ""
	end
	return ds.Settings.Row {
		label = function()
			local j = state:get().j
			return if j.online then (version(j)) else "Jcode Server"
		end,
		description = function()
			local j = state:get().j
			if not j.online then
				if j.unsupported_protocol then return "Incompatible protocol. Choose a server that supports Harness v" .. build.protocol .. "." end
				if j.status == "Connecting" then return "Connecting…" end
				return "Connect to a server to compare versions."
			end
			local rev = revision(j.revision)
			local id = if rev then " · Revision " .. string.sub(rev, 1, 10) else ""
			return "Harness v" .. build.protocol .. " connected" .. id
		end,
		detail = result,
		control = ui.show(function() return state:get().j.online end, function()
			return ds.Button {
				function() return if result() == "" then "Check compatibility" else "Check again" end,
				id = "about-check", size = "sm", tone = "secondary", on_click = review,
			}
		end),
	}
end

local function readiness()
	local s = state:get()
	local j = s.j
	if not j.online then
		return { label = "Server status unavailable", target = "Hosts", action = "Connections" }
	end
	local personal = not s.managed and not j.read_only
	if j.rollout then
		return {
			label = "Update deferred", text = j.rollout,
			target = if personal and j.cancellable_rollout then "Queue" else nil,
			action = "Review queue",
		}
	end
	if personal and (j.unconfirmed_id or #(j.queue or {}) > 0) then
		return { label = "Messages pending", text = "Check delivery before updating.", target = "Queue", action = "Review queue" }
	end
	local pending, waiting, running = false, false, false
	for _, tab in ipairs(s.tabs or {}) do
		if not tab.here then continue end
		if tab.update_deferred then
			return { label = "Update deferred", text = "Another chat on this host is holding the update." }
		end
		if tab.messages_pending then pending = true end
		if not tab.online then continue end
		if tab.session_status == "waiting" or (tab.waiting or 0) > 0 then waiting = true end
		if tab.session_status == "running" or tab.running then running = true end
	end
	if pending then
		return { label = "Messages pending", text = "Check delivery in other chats on this host." }
	end
	if waiting then
		return { label = "Request pending", text = "Answer open requests on this host before updating." }
	end
	if j.running then return { label = "Turn in progress", text = "Wait for this turn to finish before updating." } end
	if running then return { label = "Active chats", text = "Wait for turns on this host to finish before updating." } end
	return { label = "No update hold reported", text = "Reconnect after updating the server.", target = "Hosts", action = "Connections" }
end

local function server_status()
	local status = ui.computed(readiness)
	return ds.Settings.Row {
		label = function() return status:get().label end,
		detail = function() return status:get().text or "" end,
		control = ui.presence(function() return status:get().target end, function(target)
			return ds.Button {
				status:peek().action, size = "sm", tone = "ghost", on_click = function()
					if status:peek().target ~= target then return end
					route.leave_settings()
					require("@app/screens/shell/jcode").show(target)
				end,
			}
		end),
	}
end

local function view()
	return ds.Settings.Page {
		title = "About Zeron Jcode",
		description = "Version " .. build.version .. (if desktop:peek() ~= "" then " (" .. desktop:peek() .. ")" else "")
			.. " · Jcode SDK " .. string.sub(build.revision, 1, 10),
		ui.show(function() return desktop:get() ~= "" end, desktop_updates),
		ds.Settings.Section { title = "Server compatibility", ds.Settings.Group { connection(), server_status() } },
		ds.Settings.Section { title = "Release notes",
			ds.Settings.Group {
				ds.Settings.Row {
					label = "0.8.3",
					description = "Check for signed desktop updates. Start a chat in a project and review changes before sending your first message.",
				},
				ds.Settings.Row {
					label = "0.8.2",
					description = "Edit files and stage changes in each chat on a trusted Jcode host.\n"
						.. "Send attachments to a paired OpenRig agent.",
				},
				ds.Settings.Row {
					label = "0.8.1",
					description = "Let an agent show menus and panels, then review any settings changes.\n"
						.. "Try the Ristretto dark theme and new math fonts.\n"
						.. "Pin HTML previews and keep edits when reports update.\n"
						.. "Choose subscription dictation in Voice and retry failed recordings.",
				},
				ds.Settings.Row {
					label = "0.8.0",
					description = "Share tabs, split layouts and drafts across devices on the same Jcode server.\n"
						.. "Idle chats release resources and reconnect when work resumes.",
				},
			},
		},
	}
end

return { view = view, check = check }
