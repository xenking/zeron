-- A display preference, scoped like the reading position. Keep the source
-- rows intact for Results, diffs and a round trip back to Full transcript.
local ds = require("@ds")
local Tooltip = require("@ds/tooltip")
local shared = require("@app/screens/chat/shared")
local desktop = ui.shared("astra", {})
local clean = ui.persist("chat.jcode.clean", {})
local prefs = require("@app/screens/settings/prefs")
local M = {}
local function limited(j)
	return j.clean and not table.find(j.capabilities or {}, "bounded_history_v1")
end

function M.enabled(j, scope)
	if j.clean == true then return true end
	local mode = clean:get()[scope]
	return if mode == nil then prefs.clean_chat:get() else mode
end

-- Jcode history wraps reasoning lines in emphasis with invisible delimiters.
-- Leave normal Markdown, fenced samples and the original Full rows intact.
local marker = utf8.char(0x2063)
local reasoning = "^%s*%*" .. marker .. ".*" .. marker .. "%*%s*$"
local function publicReply(text)
	if not text or not string.find(text, "*" .. marker, 1, true) then return nil end
	local kept, fence, changed = {}, nil, false
	for _, line in ipairs(string.split(text, "\n")) do
		local edge = line:match("^%s*(```+)") or line:match("^%s*(~~~+)")
		if not fence and line:match(reasoning) then
			changed = true
			continue
		end
		if edge then
			if not fence then fence = edge
			elseif edge:sub(1, #fence) == fence and line:match("^%s*" .. edge .. "%s*$") then fence = nil end
		end
		table.insert(kept, line)
	end
	if changed then return (table.concat(kept, "\n"):gsub("^[ \t\r\n]*\n", "")) end
	return nil
end

function M.visible(row)
	local role = string.lower(row.role)
	local detail = row.detail or {}
	-- Jcode also uses the system role for a person's settled Ask response.
	-- Filter by metadata so quoted examples in ordinary messages survive.
	if role == "system" or role:match("^wake:%d+$") then return detail.ask ~= nil end
	if role == "compaction" or role == "file_activity" or role == "background_task"
		or role == "memory" or detail.memory or detail.hidden then return false end
	if role == "assistant" then
		local body = publicReply(row.text)
		if body ~= nil then
			return body:find("%S") ~= nil or (row.images and #row.images > 0)
				or (detail.files and #detail.files > 0) or row.trace ~= nil, body
		end
	end
	if role ~= "tool" or row.html_report or (row.images and #row.images > 0)
		or (detail.files and #detail.files > 0) then return true end
	local tool = detail.tool or {}
	local receipt = detail.receipts or tool
	if detail.ask or tool.ask or detail.name == "ask" or tool.name == "ask"
		or detail.failed or detail.error or tool.is_error or detail.complete == false
		or receipt.codemode_status == "error" or receipt.codemode_status == "interrupted" then return true end
	for _, call in ipairs(receipt.codemode_calls or {}) do
		if call.status == "error" or call.status == "interrupted" or call.status == "running" then return true end
	end
	return false
end

function M.rows(j, scope)
	local rows = j.rows or {}
	if not M.enabled(j, scope) then return rows, false end
	local result = {}
	for _, row in ipairs(rows) do
		local visible, body = M.visible(row)
		if visible then
			if body ~= nil then
				row = table.clone(row)
				row.text = body
			end
			table.insert(result, row)
		end
	end
	return result, true
end

local function set(enabled)
	local s = desktop:peek()
	local j, scope = s.j, s.bookmark_key
	if not j or not j.online or not j.session_id or not scope or shared.shown:peek() ~= scope then return end
	if M.enabled(j, scope) == enabled or limited(j) then return end
	local next_modes = table.clone(clean:peek())
	next_modes[scope] = enabled
	clean:set(next_modes)
	if j.clean then
		-- Older restored tabs may only hold a server-filtered page. Keep the
		-- server mode selected until a complete page actually replaces it.
		ui.invoke("astra", { token = s.token, op = "command", arg = {
			kind = "clean", enabled = false, anchor = (shared.anchor:peek() or {}).id,
		} })
	end
end

function M.toggle()
	local s = desktop:peek()
	if s.j then set(not M.enabled(s.j, s.bookmark_key)) end
end

function M.buttons(peer)
	local function source()
		local s = desktop:get()
		if peer then
			local p = (s.peers or {})[peer]
			return if p and p.online then p.view else nil, p and p.bookmark
		end
		return s.j, s.bookmark_key
	end
	local function button(enabled, icon, label)
		local function selected()
			local j, scope = source()
			return j and M.enabled(j, scope) == enabled
		end
		return ui.button {
			id = if peer then nil elseif enabled then "transcript-clean" else "transcript-full",
			w = 23, h = 21, px = 0, py = 0, rounded = "$radius.sm", items = "center", justify = "center",
			cursor = "pointer", label = label, tooltip = Tooltip.of(function()
				local j = source()
				if j and j.clean then
					if not enabled and limited(j) then return "Full history is unavailable on this host" end
					return if enabled then "Clean chat · Server history" else "Load full transcript from Jcode"
				end
				return label
			end),
			disabled = function()
				local j = source()
				return not enabled and j and limited(j) == true
			end,
			bg = function() return if selected() then "$zeron.inset.active" else "#00000000" end,
			hover = { bg = "$zeron.secondary.bg" },
			on_click = function() if not peer then set(enabled) end end,
			ds.Icon { name = icon, size = 14, color = function()
				return if selected() then "$text.primary" else "$text.secondary"
			end },
		}
	end
	return ui.show(function()
		local j = source()
		return j and (peer ~= nil or j.online) and j.session_id ~= nil
	end, function()
		return ui.row {
			w = 51, h = 25, shrink = 0, gap = ui.raw(1, "separator between transcript modes"),
			px = ui.raw(2, "inset for a 23 pt button"), py = ui.raw(2, "inset for a 21 pt button"),
			rounded = "$radius.md", bg = "$zeron.secondary.bg",
			button(false, "list", "Full transcript"), button(true, "chat-round-line", "Clean chat"),
		}
	end)
end

return M
