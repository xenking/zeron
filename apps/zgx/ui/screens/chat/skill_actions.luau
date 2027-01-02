-- One set of suggestion controls in the prompt strip and the catalog.
local ds = require("@ds")

return function(prefix, name, reply, disabled)
	return ui.row { shrink = 0, items = "center", gap = "$space.1",
		ds.IconButton {
			id = if prefix == "skill" then "skill-accept" else prefix .. "-queue",
			icon = "action-play", label = "Apply suggestion",
			tooltip = "Apply /" .. name .. " to the next prompt", size = "md",
			color = "$accent.text", bg = "$zeron.tone.accent.wash",
			disabled = disabled, on_click = function() reply("accept") end,
		},
		ds.IconButton {
			id = prefix .. "-dismiss", icon = "close", label = "Dismiss suggestion", tooltip = "Dismiss suggestion",
			size = "md", disabled = disabled, on_click = function() reply("dismiss") end,
		},
		ds.IconButton {
			id = prefix .. "-mute", icon = "volume-mute", label = "Mute suggestions",
			tooltip = "Mute skill suggestions for this session", size = "md", disabled = disabled,
			on_click = function() reply("mute") end,
		},
	}
end
