-- Shared search strip for embedded menu pages. Keep it outside the scroll body.
local Icon = require("@self/icon")
local EditorMenu = require("@self/editor_menu")

return function(leading: Node?, input: { [string]: any }): Node
	return ui.row {
		h = 36, w_full = true, px = "$space.3", gap = "$space.2", items = "center",
		color = "$text.tertiary",
		leading,
		Icon { name = "search", size = 14 },
		ui.input(EditorMenu.on({
			id = input.id, ref = input.ref, value = input.value, label = input.label,
			placeholder = input.placeholder, grow = 1, min_w = 0, h = 24, px = 0, border = 0,
			bg = "#00000000", focus = { border = 0, outline = 0 }, text_size = "$font.size.md",
			on_key = input.on_key,
			on_mount = function(el)
				if input.on_mount then input.on_mount(el) end
				ui.after(0, function() el:focus() end)
			end,
		})),
		input.trailing,
	}
end
