-- The only payload is the opaque action issued for this exact Core row.
local ds = require("@ds")
local feedback = require("@app/screens/chat/feedback_voice")
local M = {}
local desktop = ui.shared("astra", {})

function M.render(block)
	return M.card(desktop, block.request, function(op, arg)
		local s = desktop:peek()
		if s.token == block.owner and s.managed and s.rig.decision_owner == block.owner then
			ui.invoke("astra", { token = block.owner, op = op, arg = arg })
		end
	end)
end

M.Confirmation = ui.component(function(props)
	local prompt = props.prompt
	local submit = props.label or "Confirm"
	local answer = ui.use_state("")
	local function cancel()
		props.fire("rig", { action = "cancel", id = prompt.id })
	end
	local field, pending = feedback.role(prompt, answer, {
		reply = if prompt.attach then { scope = "rig", key = prompt.attach, button = "rig-seat-attach" } else nil,
		input_id = "role-feedback", value = answer, label = prompt.input, rows = 2, max_rows = 5, w_full = true,
		autofocus = true, dictation = false,
		on_key = function(e)
			if e.key == "Escape" then cancel() return true end
			return false
		end,
	})
	local function confirm()
		if pending() then return end
		props.fire("rig", { action = "confirm", id = prompt.id, value = answer:peek() })
	end
	return ui.column {
		w_full = true, gap = "$space.3", py = "$space.2", pr = "$space.2",
		if not prompt.inline then ds.Text { prompt.title, style = "heading", w_full = true, wrap = true } else nil,
		ds.Text { prompt.effect, tone = "secondary", w_full = true, wrap = true },
		field,
		ui.row {
			w_full = true, justify = "end", gap = "$space.2",
			ds.Button { "Cancel", label = "Cancel", id = "astra-rig-cancel", size = "sm", tone = "ghost", on_click = cancel },
			ds.Button {
				submit, id = "astra-rig-confirm", label = submit, tone = "primary", size = "sm",
				disabled = function()
					return pending() or (prompt.required and not string.find(answer:get(), "%S"))
				end,
				on_click = confirm,
			},
		},
	}
end)

function M.card(state, row, fire)
	local links, choices = {}, {}
	local recommended = nil
	local function disabled()
		local r = state:get().rig
		return r.busy or r.prompt ~= nil
	end
	for _, a in ipairs(row.actions) do
		local id = "astra-rig-action-" .. a.id
		local function activate()
			if not disabled() then fire("rig", { action = "click", id = a.id }) end
		end
		if a.is_link then
			local icon = if a.label == "Trace" then "clock-circle"
				elseif string.find(a.label, "Open Jcode", 1, true) then "arrow-up-right" else "chat-round-line"
			table.insert(links, ds.IconButton {
				id = id, label = a.label, tooltip = a.label, icon = icon, size = "sm", tone = "quiet",
				disabled = disabled, on_click = activate,
			})
		else
			-- Only an explicit recommendation gets emphasis. No keyboard default.
			local primary = row.decision.recommended == #choices + 1 and not recommended
			local button = ds.Button {
				id = id, label = a.label, size = "sm", tone = if primary then "primary" else "secondary",
				disabled = disabled, on_click = activate, tooltip = if #a.label > 22 then a.label else nil,
				ui.text { a.label, literal = true, max_w = 212, truncate = true },
			}
			if primary then recommended = button else table.insert(choices, button) end
		end
	end
	if recommended then table.insert(choices, recommended) end
	local function prompt()
		local p = state:get().rig.prompt
		if p and p.inline then
			for _, a in ipairs(row.actions) do
				if a.id == p.inline then return { { prompt = p, label = a.label } } end
			end
		end
		return {}
	end
	return ui.column {
		id = "rig-decision-" .. row.actions[1].id,
		w_full = true, min_w = 0, p = "$space.3", gap = "$space.2", rounded = "$radius.xl",
		bg = "$zeron.secondary.bg", border = 1, border_color = "$border",
		ui.scroll {
			w_full = true, max_h = 152,
			ui.column {
				w_full = true, min_w = 0, gap = "$space.1",
				ui.row {
					w_full = true, items = "center", gap = "$space.1",
					ds.Text { row.label, style = "body", weight = "$font.weight.semibold", grow = 1, min_w = 0, wrap = true },
					links,
				},
				if row.decision.body ~= "" then ds.Text {
					row.decision.body, tone = "secondary", w_full = true, wrap = true, selectable = true,
				} else nil,
			},
		},
		ui.show(function() return #prompt() == 0 end, function()
			return ui.row {
				w_full = true, items = "center", justify = "end", gap = "$space.2", flex_wrap = true, choices,
			}
		end),
		ui.each(ui.computed(prompt), function(entry)
			return M.Confirmation { prompt = entry.prompt, label = entry.label, fire = fire }
		end, { key = function(entry) return entry.prompt.id end, w_full = true }),
	}
end

return M
