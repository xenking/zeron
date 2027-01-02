-- Settled Ask records use the same presentation whether their source was
-- a tool result, a client-opened question or a historical wake message.
local ds = require("@ds")
local M = {}

local function clean(text)
	if type(text) ~= "string" then return "" end
	-- The gallery owns attachment links, never print a transport token here.
	text = text:gsub("session%-file://[^%s]+ %([^\n]- bytes%)", "Attachment")
		:gsub("session%-file://[^%s]+", "Attachment"):gsub("%[#file %d+%]", "Attachment")
	return text:match("^%s*(.-)%s*$")
end

function M.project(row)
	local d = row.detail or {}
	local tool = d.tool or {}
	local ask = d.ask or tool.ask
	if not ask and (string.lower(row.role) ~= "tool" or (d.name or tool.name) ~= "ask") then return nil end
	if not ask and (d.complete == false or tool.is_error or d.failed or d.error) then return nil end
	if type(ask) ~= "table" then ask = {} end
	local input = tool.input or d.input
	if type(input) == "string" then
		local ok, decoded = pcall(ui.json.decode, input)
		input = if ok then decoded else nil
	end
	if type(input) ~= "table" then input = {} end
	local response = ask.response or {}
	local answers, lines, summary = response.answers or {}, {}, {}
	local text = clean(row.text)
	local declined = ask.response and response.answers == nil and response.fields == nil
		or text:match("^Declined") or text == "User declined to answer the questions."
	local withdrawn = ask.withdrawal_reason or text:match("^Withdrawn")
	local status = if withdrawn then "Withdrawn" elseif declined then "Declined" else "Answered"
	local function add(kind, value)
		local body = clean(value)
		if body == "" then return end
		table.insert(lines, {kind=kind, text=body})
		table.insert(summary, body)
	end
	local questions = ask.questions or input.questions
	if type(questions) ~= "table" then questions = {} end
	if #questions == 0 then add("question", ask.question or input.question or input.intent or d.intent) end
	for i, q in ipairs(questions) do
		add("question", if type(q) == "table" then q.question else q)
		local a = answers[i] or {}
		for _, label in ipairs(a.selected or {}) do
			add("choice", label)
			add("note", (a.comments or {})[label])
		end
		add("answer", a.other)
	end
	local fields, keys = response.fields or {}, {}
	for k in pairs(fields) do table.insert(keys, k) end
	table.sort(keys)
	for _, k in ipairs(keys) do
		local v = fields[k]
		if type(v) == "table" then
			local labels = {}
			for _, item in ipairs(v) do
				if type(item) ~= "table" then table.insert(labels, tostring(item)) end
			end
			v = table.concat(labels, ", ")
		end
		if v ~= "" then add("answer", k .. " · " .. tostring(v)) end
	end
	if withdrawn then add("note", ask.withdrawal_reason)
	elseif not ask.response and not declined then
		local answer = clean(ask.answer or text:gsub("^Answered[^\n]*\n?", ""))
		-- Older hosts only provided a human-readable result and the input.
		if answer ~= "" and not answer:match("^%s*[%[{]") and answer ~= (summary[1] or "") then
			add("answer", answer)
		elseif not text:match("^Answered") then
			status = "Decision"
		end
	end
	local by = clean(ask.answered_by)
	if by ~= "" and by ~= "client astra-zgx" then status ..= " · " .. by end
	return {decision=true, status=status, lines=lines, summary=status .. "\n" .. table.concat(summary,"\n")}
end

function M.render(block)
	local id = block:peek().row.id
	return ui.presence(function() return block:get().row.event.summary end, function()
		local event = block:peek().row.event
		local children = {}
		for i, line in ipairs(event.lines) do
			local question, note = line.kind == "question", line.kind == "note"
			table.insert(children, ui.row {
				w_full = true, min_w = 0, items = "start", gap = "$space.2",
				mt = if question and i > 1 then "$space.2" else 0,
				if question then nil elseif line.kind == "choice" then ui.column {
					pt = ui.raw(3, "align check with first line"), shrink = 0, ds.Icon { name = "check", size = 14, color = "$accent" },
				} else ui.div { w = 14, shrink = 0 } ,
				ds.Text { line.text, style = if note then "caption" else "body",
					tone = if note then "secondary" else "primary", grow = 1, basis = 0, min_w = 0,
					weight = if question then "$font.weight.semibold" else nil, wrap = true, selectable = true },
			})
		end
		return ui.column {
			id = "decision-history-" .. id, w_full = true, min_w = 0, gap = "$space.1",
			px = "$space.3", py = "$space.2", rounded = "$radius.lg",
			bg = "$zeron.secondary.bg", border = 1, border_color = "$border",
			ui.row { w_full = true, min_w = 0, items = "center", gap = "$space.2",
				ds.Icon { name = "chat-round-line", size = 14, color = "$accent" },
				ds.Text { event.status, style = "caption", tone = "secondary", min_w = 0, wrap = true },
			},
			children,
		}
	end, { w_full = true, min_w = 0 })
end

return M
