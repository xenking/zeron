-- A display preference, scoped like the reading position. Keep the source
-- rows intact for Results, diffs and a round trip back to Full transcript.
local ds = require("@ds")
local Tooltip = require("@ds/tooltip")
local shared = require("@app/screens/chat/shared")
local desktop = ui.shared("astra", {})
local clean = ui.persist("chat.jcode.clean", {})
local prefs = require("@app/screens/settings/prefs")
local M = {}
local events = require("@app/screens/chat/history_events")
local unfolded = ui.shared("chat.jcode.unfolded", {})
local function limited(j)
	return j.clean and not table.find(j.capabilities or {}, "bounded_history_v1")
end

function M.enabled(j, scope)
	if j.clean == true then return true end
	local mode = clean:get()[scope]
	return if mode == nil then prefs.clean_chat:get() else mode
end

-- Jcode history wraps reasoning lines in emphasis with invisible delimiters.
-- Leave normal Markdown, fenced samples and the underlying history intact.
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

-- Failures are inspected in Full, including when work is expanded.
local function toolState(detail)
	local tool = detail.tool or {}
	local receipt = detail.receipts or tool
	local name = detail.name or tool.name
	if detail.ask or tool.ask then return "visible" end
	local running = detail.complete == false or receipt.codemode_status == "running"
	local failed = detail.failed or detail.error or tool.is_error or receipt.codemode_status == "error"
		or receipt.codemode_status == "failed" or receipt.codemode_status == "interrupted"
	for _, call in ipairs(receipt.codemode_calls or {}) do
		if call.status == "running" then running = true end
		if call.status == "error" or call.status == "interrupted" or call.status == "failed" then failed = true end
	end
	return if failed then "failed" elseif running or name == "ask" then "visible" else "ok"
end

function M.visible(row)
	if row.event then return not row.event.full_only end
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
				or (detail.files and #detail.files > 0), body
		end
	end
	if role ~= "tool" or row.html_report or (row.images and #row.images > 0)
		or (detail.files and #detail.files > 0) then return true end
	return toolState(detail) == "visible"
end

function M.toggle_work(key)
	unfolded:set_key({key}, if unfolded:peek()[key] then nil else true)
end

local function prompt(role)
	return role == "user" or role == "human" or role == "jarvis_user"
end

-- Skip private runtime records before either view measures its rows. Never
-- match arbitrary prose: a user may be explaining a system or XML example.
local function publicRows(j, clean)
	local result = {}
	for _, row in ipairs(j.rows or {}) do
		local role, d = string.lower(row.role), row.detail or {}
		-- A wait receipt can be on another page than its settled opener.
		if role == "tool" and (d.tool or {}).ask_receipt then continue end
		-- Interactive Ask lives in the composer until the settlement arrives.
		if role == "tool" and (d.name or (d.tool or {}).name) == "ask"
			and not (d.ask or (d.tool or {}).ask) and d.complete == false then continue end
		-- Remove failed receipts before folding so unfolding a clean turn cannot
		-- reveal one. Retain independent artifacts and the original Full record.
		if clean and role == "tool" and toolState(d) == "failed" and not row.html_report then
			if not ((row.images and #row.images > 0) or (d.files and #d.files > 0)) then continue end
			row = {id=row.id, role="media", text="", images=row.images, detail={files=d.files}}
			role, d = row.role, row.detail
		end
		if clean and row.trace and (row.trace.failures or 0) > 0 then
			row = table.clone(row)
			row.trace = table.clone(row.trace)
			row.trace.failures = 0
		end
		if role == "compaction" or role == "background_task" or role == "file_activity" then continue end
		if (role == "system" or role:match("^wake:%d+$")) and not d.ask then continue end
		if d.hidden or d.memory or role == "memory" or role:match("^memory ") then
			if clean or not role:match("^memory ") or not d.hidden then continue end
			-- Only the masked label supplied by the host can enter Full.
			row = {id=row.id, role=row.role, detail=d, text="", event={summary=row.role, icon="clock-circle", full_only=true}}
		elseif role == "assistant" then
			local body = publicReply(row.text)
			if body ~= nil then
				row = table.clone(row)
				row.text = body
			end
			if not (row.text or ""):find("%S") and #(row.images or {}) == 0 and #(d.files or {}) == 0
				and not (j.running and row.id == j.rows[#j.rows].id) then continue end
		end
		table.insert(result, row)
	end
	return events.project(result, clean)
end

-- The journal follows the latest assistant packet while work is in flight.
-- Only a final reply can own an inline disclosure. Keep the original trace
-- available to the timeline, never transfer its timing to another message.
local function finalReplies(rows, running)
	local final, atEnd = {}, not running
	for i = #rows, 1, -1 do
		local row = rows[i]
		local role, d = string.lower(row.role), row.detail or {}
		local t = row.trace or {}
		local reply = role == "assistant" or (role == "tool" and (d.tool or {}).name == "user_response")
		if atEnd and reply and (row.text or ""):find("%S") and not d.command
			and t.status ~= "running" and t.status ~= "waiting" and t.status ~= "queued" then
			final[i] = true
		elseif row.trace then
			rows[i] = table.clone(row)
			rows[i].trace = nil
			rows[i].grouped = true
		end
		if prompt(role) then atEnd = true
		elseif not (row.event and row.event.full_only) then atEnd = false end
	end
	return final
end

-- A tool's preview belongs with its receipt. Decisions, independent
-- attachments, reports and live work remain visible outside the fold.
local function canFold(row)
	local role, d = string.lower(row.role), row.detail or {}
	if row.trace or d.ask or row.html_report or (d.files and #d.files > 0) then return false end
	if role ~= "tool" and row.images and #row.images > 0 then return false end
	if row.event then return row.event.full_only end
	if role == "assistant" then return not d.command end
	if role ~= "tool" then return false end
	local state = toolState(d)
	local name = d.name or (d.tool or {}).name
	return state ~= "visible" and name ~= "applet" and name ~= "user_response", state == "failed"
end

function M.rows(j, scope, reveal)
	local clean = M.enabled(j, scope)
	local rows, open = publicRows(j, clean), unfolded:get()
	local final = finalReplies(rows, j.running)
	local result, first, receipt, failed = {}, 1, false, false
	local function emit(a, b, all)
		for k = a, b do
			local row = rows[k]
			if all or not clean or M.visible(row) then table.insert(result, row) end
		end
	end
	for i, row in ipairs(rows) do
		local role, trace = string.lower(row.role), row.trace
		local fold, errorReceipt = canFold(row)
		if fold and not final[i] then
			if errorReceipt then failed = true end
			if role == "tool" and ((row.detail or {}).tool or {}).id then receipt = true end
		else
			local d = row.detail or {}
			local duration = (d.stats or {}).duration_secs or d.observed_turn_secs
			local covered = not failed or (trace and (trace.failures or 0) > 0)
			if covered and final[i] and first < i and (trace or duration or receipt) then
				local id = (trace and trace.turn) or row.id
				local key = ui.json.encode({scope or j.session_id, id})
				local expanded = open[key] == true
				if reveal and not expanded then
					for k = first, i - 1 do
						if rows[k].id == reveal then M.toggle_work(key) return true end
					end
				end
				table.insert(result, { id = "work:" .. key, role = "work", text = "", trace = trace,
					work = {id=id, key=key, expanded=expanded, count=i-first,
						duration_ms=if duration then duration * 1000 else nil} })
				if expanded then emit(first, i - 1, true) end
				row = table.clone(row)
				row.trace, row.grouped = nil, true
			else
				emit(first, i - 1, false)
			end
			if not clean or M.visible(row) then table.insert(result, row) end
			first, receipt, failed = i + 1, false, false
		end
	end
	if reveal then return false end
	emit(first, #rows, false)
	return result, clean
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
