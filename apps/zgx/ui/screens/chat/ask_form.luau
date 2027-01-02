-- The same inert layout as an applet, with typed fields owned by this Ask.
-- Only Submit reads the values. The worker validates them against the original view.
local ds = require("@ds")
local parse = require("@app/screens/chat/express_value")
local Choice = require("@app/screens/chat/express_choice")
local Surface = require("@app/screens/chat/surfaces")
local Voice = require("@app/screens/chat/feedback_voice")

local function initial(f)
	if f.kind == "toggle" then return f.initial == true end
	if f.kind == "multiple" then return f.initial or {} end
	if f.kind == "choice" then return f.initial end
	return if f.initial ~= nil then tostring(f.initial) else ""
end

return function(_c, d, inputs, first, inputState)
	local attempted = ui.use_state(false)
	local fields, values = {}, {}
	for i, f in ipairs(d.fields) do
		fields[f.id] = f
		-- Clearing an optional selector must also clear its default after a remount.
		local cleared = "cleared:" .. f.id
		local slot = if Voice.sensitive(f.id .. " " .. f.label .. " " .. (f.placeholder or "")) then nil else "f" .. i
		local state = inputState(inputs, f.id, if inputs and inputs[cleared] then nil else initial(f), slot, f.options, f.kind)
		if inputs and f.kind == "choice" and f.initial ~= nil then
			ui.effect(function() inputs[cleared] = state:get() == nil end)
		end
		values[f.id] = state
	end
	local function render(node)
		local f = fields[node.bind]
		if not f then return Surface.presentation(node, render) end
		local value = values[f.id]
		local name = f.label .. (if f.required then " *" else "")
		local function errorText()
			if not attempted:get() then return nil end
			local _, issue = parse(f, value:get())
			return issue
		end
		if f.kind == "toggle" then
			return ui.row { min_w = 0, items = "center", gap = "$space.2",
				ds.Switch { label = f.label, value = value },
				ds.Text { f.label, wrap = true, min_w = 0, grow = 1 },
			}
		elseif f.kind == "choice" or f.kind == "multiple" then
			return ui.column { w_full = true, min_w = 0, gap = "$space.1",
				ds.Text { name, style = "caption", weight = "$font.weight.medium", wrap = true },
				Choice { value = value, label = f.label, options = f.options, multiple = f.kind == "multiple",
					dropdown = f.mode == "dropdown", required = f.required },
				ui.show(errorText, function()
					return ds.Text { function() return errorText() or "" end, style = "caption", tone = "danger", wrap = true }
				end),
			}
		end
		local id = "decision-" .. d.stamp .. "-" .. f.id
		local multiline = f.kind == "multiline"
		local props = {
			value = value, input_id = id, label = name, error = errorText,
			placeholder = node.placeholder or "", rows = 2, max_rows = 7,
			w_full = true, autofocus = first and f == d.fields[1], dictation = false,
		}
		if f.kind ~= "number" and not Voice.sensitive(f.id .. " " .. f.label .. " " .. props.placeholder) then
			props.reply = require("@app/screens/chat/feedback_media").ask(d, 0, id, nil, f.id)
			return Voice.field(props, id, multiline, nil, { decision = d.stamp, source = d.source })
		end
		return if multiline then ds.TextArea(props) else ds.TextField(props)
	end
	local function collect()
		attempted:set(true)
		local out = {}
		for _, f in ipairs(d.fields) do
			local value, issue = parse(f, values[f.id]:peek())
			if issue then return nil, true end
			out[f.id] = value
		end
		return if next(out) then out else nil, false
	end
	if d.layout then return render(d.layout), collect end
	local children = {}
	for i, f in ipairs(d.fields) do children[i] = render({ bind = f.id }) end
	return ui.column { w_full = true, gap = "$space.2", children }, collect
end
