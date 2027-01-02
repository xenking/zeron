-- The transcript stays read-only. Core may offer one seat-bound decision.
local ds = require("@ds")
local shared = require("@app/screens/chat/shared")
local roles = require("@app/screens/shell/roles")

return function(state, action)
	local function role()
		local s = state:get()
		return s.j.online and roles.for_session(s, s.j.session_id) or nil
	end
	local function current()
		local s = state:get()
		if s.managed and s.j.online and s.rig and s.rig.decision_owner == s.token then return s.rig end
		return nil
	end
	local function notice()
		local r = current()
		return if r then r.notice or "" else ""
	end
	local footer = ui.row {
		id = "managed-chat", items = "center", w_full = true, min_w = 0,
		gap = "$space.2", px = "$space.3", py = "$space.2",
		ui.show(function() return role() ~= nil end, function()
			return ds.Icon {
				name = function() local r = role() return if r then r.icon else "users-group-rounded" end,
				color = function() local r = role() return if r then r.color else "$text.secondary" end,
				size = 16,
			}
		end),
		ds.Text { function()
			local r = role()
			return if r then r.name else "OpenRig"
		end, style = "body", weight = "$font.weight.semibold", truncate = true },
		ds.Text { function() return if state:get().j.online then "Read only" else "Offline" end,
			tone = "secondary", style = "caption", truncate = true },
		ui.div { grow = 1, min_w = 0 },
		ds.Button {
			"Back to Fleet", label = "Back to Fleet", id = "back-to-fleet",
			size = "sm", tone = "ghost", on_click = function()
				if state:peek().managed then require("@app/screens/shell/jcode").fleet() end
			end,
		},
	}
	return ui.column {
		w_full = true, min_w = 0,
		-- The normal composer is unmounted. Its former height must not
		-- obscure the transcript's end or leave a gap below an inline card.
		on_resize = function(size)
			if state:peek().managed and size.h > 0 then
				shared.dock_h:set(size.h)
				shared.dock_target:set(size.h)
			end
		end,
		action,
		ui.show(function() return notice() ~= "" end, function()
			return ds.Text { notice, tone = "secondary", style = "caption", wrap = true, w_full = true, px = "$space.3" }
		end),
		footer,
	}
end
