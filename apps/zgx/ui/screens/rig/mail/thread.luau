-- All capabilities come from the selected Studio snapshot. Text is only
-- submitted by an explicit click, never by focus, dictation or a refresh.
local ds = require("@ds")
local C = require("@app/screens/rig/mail/common")

local function actions(...)
	return ui.row { w_full = true, items = "center", justify = "end", flex_wrap = true, gap = "$space.2", ... }
end

local function attachments(c)
	local links = {}
	for i, link in ipairs(c.item.links or {}) do
		if link.page == "Files" and link.ref and C.nonempty(link.ref.root) ~= "" and C.nonempty(link.ref.path) ~= "" then
			table.insert(links, C.button("file-" .. i, link.label, function()
				c.openFile(link.ref)
			end, c.disabled, "secondary", "document"))
		end
	end
	if #links == 0 then return nil end
	return ui.row { w_full = true, flex_wrap = true, gap = "$space.2", links }
end

local function editor(c, mode, title, placeholder)
	local item = c.item
	local owner = c.p.state:peek().token
	local binding = if mode == "ask" then c.current:get().attach else nil
	local key = if binding then "rig-mail-" .. owner .. "-" .. binding else nil
	local slot = "astra.mail." .. (key or item.draft or item.id) .. "." .. mode
	local text = ui.shared(slot, "")
	local limit = if mode == "withdrawn" then 300 else 4000
	local function cancel()
		if c.disabled() then return end
		if key and c.p.state:peek().token == owner then
			c.p.fire("reply_file", { scope = "rig", key = key, discard = true })
			text:set((text:peek():gsub("%[#draft%-%x+%]", "")))
		end
		c.writing:set("")
	end
	local field, pending = c.p.voice(item.id, text, {
		reply = if key then { scope = "rig", key = key, button = "rig-mail-attach" } else nil,
		value = text, input_id = "rig-mail-field", name = title, placeholder = placeholder,
		rows = 2, max_rows = 7, autofocus = true, dictation = false, w_full = true,
		on_key = function(e)
			if e.key == "Escape" then cancel() return true end
			return false
		end,
	})
	local function overflow()
		-- Studio measures UTF-16 code units, including two for emoji.
		local value = text:get()
		if #value <= limit then return false end
		local n = 0
		for _, cp in utf8.codes(value) do
			n += if cp > 0xffff then 2 else 1
			if n > limit then return true end
		end
		return false
	end
	local function disabled()
		if key and (c.current:get().attach ~= binding or c.p.state:get().token ~= owner) then return true end
		return c.disabled() or pending() or overflow() or not string.find(text:get(), "%S")
	end
	local function send()
		if disabled() then return end
		local action = if mode == "withdrawn" then "layer" else mode
		local arg = { action = action, text = text:peek(), reply_key = key }
		if mode == "withdrawn" then arg.layer = "withdrawn" end
		c.send(arg, text)
	end
	return ui.column {
		w_full = true, gap = "$space.2",
		field,
		ui.show(overflow, function() return C.muted("Limit " .. limit .. " characters") end),
		actions(
			C.button("cancel", "Cancel", cancel, c.disabled),
			C.button("send", title, send, disabled, "primary")
		),
	}
end

local function options(c, q, index)
	local rows = {}
	local function choose(option)
		if c.disabled() then return end
		c.send({ action = "answer", choices = { [q.id] = option.id } })
	end
	local chosen = q.selected and q.selected ~= ""
	local recommended
	for i, option in ipairs(q.options or {}) do
		if not chosen or q.selected == option.id then
			local button = C.button("answer-" .. index .. "-" .. i, option.label, function()
				if c.item.answer and not chosen then choose(option) end
			end, function() return chosen or not c.item.answer or c.disabled() end,
				if option.recommended and not chosen then "primary" else "secondary",
				if chosen then "check" else nil)
			if option.recommended and not recommended then recommended = button
			else table.insert(rows, button) end
		end
	end
	if recommended then table.insert(rows, recommended) end
	local heading = C.nonempty(q.title)
	if heading == c.item.title or heading == c.item.text then heading = "" end
	return ui.column { w_full = true, gap = "$space.2",
		if heading ~= "" then ds.Text { heading, wrap = true, w_full = true } else nil,
		actions(rows),
	}
end

local function step(c, q, index)
	local function checked() return q.selected == q.done end
	return ui.button {
		id = "rig-mail-step-" .. index, label = q.title, w_full = true, gap = "$space.2", items = "center",
		px = "$space.2", py = "$space.1", rounded = "$radius.md", hover = { bg = "$hover" },
		bg = "#00000000", disabled = function() return not c.item.answer or checked() or c.disabled() end,
		on_click = function()
			if c.item.answer and not checked() then
				c.send({ action = "answer", choices = { [q.id] = q.done } })
			end
		end,
		ds.Icon { name = if checked() then "check-circle" else "clock-circle", size = 16,
			color = if checked() then "$zeron.tone.success.ink" else "$text.secondary" },
		ds.Text { q.title, grow = 1, min_w = 0, wrap = true },
	}
end

local function decision(c)
	local item = c.item
	if item.kind == "closed" then
		local rows = {}
		for _, question in ipairs(item.questions or {}) do
			for _, option in ipairs(question.options or {}) do
				if question.selected == option.id then
					table.insert(rows, ui.row { w_full = true, gap = "$space.2", items = "center",
						ds.Icon { name = "check-circle", size = 16, color = "$zeron.tone.success.ink" },
						ds.Text { if question.title == item.title then option.label else C.join(question.title, option.label),
							grow = 1, min_w = 0, wrap = true, selectable = true },
					})
				end
			end
		end
		return if #rows == 0 then nil else ui.column { w_full = true, gap = "$space.2", rows }
	end
	local cards, done, total = {}, 0, 0
	for i, q in ipairs(item.questions or {}) do
		if q.done and q.done ~= "" and #(q.options or {}) == 1 then
			total += 1
			if q.selected == q.done then done += 1 end
			table.insert(cards, step(c, q, i))
		elseif #(q.options or {}) > 0 then table.insert(cards, options(c, q, i)) end
	end
	if #cards == 0 and not (item.free or item.decline or item.reply or item.restore) then return nil end
	local function compose(mode)
		return function()
			if not c.disabled() then c.writing:set(mode) end
		end
	end
	local more = {}
	if item.answer and item.free and #cards > 0 then
		table.insert(more, { value = "answer", label = "Write answer", icon = "pen-new-square" })
	end
	if item.decline then
		table.insert(more, { value = "withdrawn", label = "Decline", icon = "close" })
	end
	local function reply()
		return C.button("reply", if item.resume then "Reply & resume" else "Reply", compose("reply"),
			c.disabled, if #cards > 0 then "ghost" else "secondary")
	end
	return ui.column {
		id = "rig-mail-decision", w_full = true, min_w = 0, gap = "$space.3", p = "$space.3",
		rounded = "$radius.xl", border = 1, border_color = "$border", bg = "$zeron.secondary.bg",
		ui.row { w_full = true, items = "center", gap = "$space.2",
			ds.Icon { name = if total > 0 then "checklist" else "status-input", size = 15, color = "$zeron.tone.warning.ink" },
			ds.Text { if total > 0 then "Checklist" elseif item.answer then "Your decision" else "Response",
				weight = "$font.weight.semibold", style = "caption", grow = 1, min_w = 0, truncate = true },
			if total > 0 then ds.Text { done .. " of " .. total, style = "caption", tone = "secondary" } else nil,
			ui.show(function() return c.writing:get() == "" end, function()
				return ui.row { items = "center", gap = "$space.1",
					if item.reply and #cards > 0 then reply() else nil,
					if #more > 0 then ds.Dropdown {
						value = ui.use_state(nil), items = more, label = "More actions", search = false, width = 183,
						placement = { side = "bottom", align = "end", offset = 4 },
						trigger = function(menu)
							return C.icon("more", "more-horizontal", "More actions", menu.toggle, c.disabled)
						end,
						on_choose = function(mode) compose(mode)() end,
					} else nil,
				}
			end),
		},
		ui.show(function() return c.writing:get() == "" end, function()
			local buttons = {}
			if item.restore then
				table.insert(buttons, C.button("restore", "Move back", function()
					c.send({ action = "layer", layer = "current" })
				end, c.disabled, "secondary"))
			end
			if item.reply and #cards == 0 then table.insert(buttons, reply()) end
			if item.answer and item.free and #cards == 0 then
				table.insert(buttons, C.button("answer", "Write answer", compose("answer"), c.disabled, "primary"))
			end
			return ui.column { w_full = true, gap = "$space.2", cards, if #buttons > 0 then actions(buttons) else nil }
		end),
		ui.show(function() return c.writing:get() == "withdrawn" end, function()
			return editor(c, "withdrawn", "Decline", "Reason for declining")
		end),
		ui.show(function() return c.writing:get() == "reply" end, function()
			return editor(c, "reply", if item.resume then "Reply & resume" else "Send reply", "Add a reply")
		end),
		ui.show(function() return c.writing:get() == "answer" end, function()
			return editor(c, "answer", "Send answer", "Your answer")
		end),
	}
end

local function discussion(c)
	local item = c.item
	local function messages()
		local row = c.current:get()
		return if row and row.id == item.id then row.thread or {} else {}
	end
	return ui.column {
		w_full = true, gap = "$space.3",
		ui.show(function() return #messages() > 0 end, function()
			return ui.column {
				w_full = true, gap = "$space.3", C.line(),
				ui.row { w_full = true, items = "center", gap = "$space.2",
					ds.Text { "Discussion", weight = "$font.weight.semibold", style = "caption" },
					ds.Text { function() return tostring(#messages()) end, tone = "tertiary", style = "caption" },
				},
				ui.each(ui.computed(messages), function(_, _, entry)
					return ui.row { items = "start", w_full = true, gap = "$space.2",
						C.badge(entry:peek().author),
						ui.column { grow = 1, min_w = 0, gap = "$space.1",
							ds.Text { function() return entry:get().author end, weight = "$font.weight.semibold",
								style = "caption", wrap = true, w_full = true },
							ds.Text { function()
								local message = entry:get()
								return message.text .. (if message.truncated then "…" else "")
							end, tone = "secondary",
								wrap = true, selectable = true, w_full = true },
						},
						if entry:peek().at ~= item.at then C.stamp(entry:peek().at) else nil,
					}
				end, { w_full = true, gap = "$space.3" }),
				ui.show(function() return c.current:get().more == true end, C.muted("Recent messages only")),
			}
		end),
		ui.show(function() return c.writing:get() == "" end, function()
			return actions(
				ui.show(function() return item.messages and not c.current:get().loaded end, function()
					return C.button("discussion", "Open discussion", function()
						c.send({ action = "messages" })
					end, c.disabled, "ghost", "chat-round-line")
				end),
				ui.show(function() return c.current:get().ask == true end, function()
					return C.button("ask", "Ask " .. item.author, function()
						if not c.disabled() then c.writing:set("ask") end
					end, c.disabled, "ghost", "pen-new-square")
				end),
				if item.send then C.button("request", "Ask agent", function()
					if not c.disabled() then c.writing:set("request") end
				end, c.disabled, "secondary", "pen-new-square") else nil
			)
		end),
		ui.show(function() return c.writing:get() == "ask" end, function()
			return editor(c, "ask", "Ask " .. item.author, "Ask a follow-up")
		end),
		ui.show(function() return c.writing:get() == "request" end, function()
			return editor(c, "request", "Send request", "Ask " .. item.author)
		end),
	}
end

return ui.component(function(c)
	local item = c.item
	local network = c.layer == "sent" or c.layer == "messages"
	local outgoing = network or c.layer == "replies"
	c.writing = ui.use_state("")
	local function byline()
		local sender = C.nonempty(item.sender, "You")
		local author = C.nonempty(item.author, "OpenRig")
		return ui.row {
			w_full = true, gap = "$space.2", items = "center",
			C.badge(author, network),
			ds.Text { if outgoing then sender else author, weight = "$font.weight.semibold", max_w = 168, truncate = true },
			ds.Icon { name = "arrow-right", size = 12, color = "$text.secondary" },
			ds.Text { if outgoing then author else "You", grow = 1, min_w = 0, truncate = true, style = "caption", tone = "secondary" },
			C.stamp(item.at),
		}
	end
	local meta = C.join(item.machine, item.ref, C.status(item.status))
	return ui.scroll {
		id = "rig-mail-reader", w_full = true, grow = 1, basis = 0, min_h = 0,
		ui.column { w_full = true, items = "center", px = "$space.4", py = "$space.4",
			ui.column { w_full = true, max_w = 650, min_w = 0, gap = "$space.4", pb = "$space.5",
				ui.column { w_full = true, gap = "$space.1", byline(), if meta ~= "" then C.muted(meta) else nil },
				ui.column { w_full = true, gap = "$space.2",
					if item.title ~= "" and item.title ~= item.author then ds.Text { item.title, text_size = "$font.size.xl", line_height = "$font.line.xl",
						weight = "$font.weight.semibold",
						wrap = true, w_full = true, selectable = true } else nil,
					if item.text ~= "" and item.text ~= item.title then ds.Text {
						item.text, tone = "secondary", w_full = true, wrap = true, selectable = true,
					} else nil,
					if item.detail and item.detail ~= "" and item.detail ~= item.title and item.detail ~= item.text then
						C.muted(item.detail) else nil,
				},
				attachments(c),
				decision(c),
				discussion(c),
			},
		},
	}
end)
