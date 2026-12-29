-- A managed Jcode transcript is read-only. Its owner and actions live in Fleet.
local ds = require("@ds")
local roles = require("@app/screens/shell/roles")

return function(state)
	local function role()
		local s = state:get()
		return s.j.online and roles.for_session(s, s.j.session_id) or nil
	end
	return ui.row {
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
end
