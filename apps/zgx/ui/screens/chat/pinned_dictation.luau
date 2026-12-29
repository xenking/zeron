-- Only the offscreen copy can collapse. Its height never participates in
-- transcript layout, and its state keeps no speech or message contents.
local ds = require("@ds")
local prefs = require("@app/screens/settings/prefs")
local shared = require("@app/screens/chat/shared")
local store = require("@app/screens/chat/store")

return function(first, list, foot)
	local prompt = ui.computed(function()
		local id = first:get()
		local index = id and store.messages:index_of("id", id)
		if not index then return nil end
		for i = index, 1, -1 do
			local row = store.messages:at(i)
			if row.role == "user" then
				return if i < index and row.dictated and row.text ~= "" then row else nil
			end
		end
		return nil
	end)
	return ui.column {
		absolute = true, top = 6, left = 32, right = 32, items = "center",
		ui.column { w_full = true, max_w = function() return prefs.conversation_width:get() + 24 end,
			ui.presence(function()
				local row, scope = prompt:get(), shared.shown:get()
				return if row and scope then tostring(#scope) .. "/" .. scope .. "/" .. row.id else nil
			end, function(key)
				local expanded = ui.shared("chat.dictation.expanded." .. key, false)
				local offset = ui.shared("chat.dictation.offset." .. key, 0)
				-- Keep the toggle mounted as the preview switches to a scroll view.
				local long = ui.use_state(expanded:peek())
				local limit = 3 * ui.theme.get("font.line.sm")
				local function words()
					local row = prompt:get()
					return if row then row.text else ""
				end
				return ui.column {
					w_full = true, items = "end",
					ui.row {
						id = "pinned-dictation", w = "80%", items = "start", gap = "$space.2",
						px = "$space.3", py = "$space.2", rounded = "$zeron.prose.bubble.radius",
						bg = "$zeron.menu.solid", border = 1, border_color = "$border",
						ds.Icon { name = "microphone", size = 14, color = "$text.secondary" },
						ui.column { grow = 1, min_w = 0, basis = 0,
							ui.show(expanded, function()
								return ui.scroll {
									id = "pinned-dictation-body", w_full = true, offset = offset,
									max_h = function() return math.max(limit, ((list.height or 0) - foot()) * 0.45) end,
									ds.Text { words, w_full = true, wrap = true, selectable = true, style = "caption" },
								}
							end, function()
								return ui.column { w_full = true, max_h = limit, overflow = "hidden",
									fade = function() return { 0, if long:get() then 12 else 0 } end,
									ds.Text { words, shrink = 0, w_full = true, wrap = true, style = "caption",
										on_resize = function(size) long:set(size.h > limit + 0.5) end },
								}
							end),
						},
						ui.show(long, function()
							return ds.IconButton {
								id = "pinned-dictation-toggle", size = "sm", expanded = expanded,
								icon = function() return if expanded:get() then "alt-arrow-up" else "alt-arrow-down" end,
								label = function() return if expanded:get() then "Collapse dictated message" else "Expand dictated message" end,
								on_click = function() expanded:toggle() end,
							}
						end),
					},
				}
			end, { w_full = true }),
		},
	}
end
