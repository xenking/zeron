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
	return if failed then "failed" elseif name == "ask" then "visible" elseif running then "running" else "ok"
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
	if role ~= "tool" or row.html_report
		or (detail.files and #detail.files > 0) then return true end
	return toolState(detail) == "visible"
end

function M.toggle_work(key)
	unfolded:set_key({key}, if unfolded:peek()[key] then nil else desktop:peek().bookmark_key)
end

local function prompt(role)
	return role == "user" or role == "human" or role == "jarvis_user"
end

-- Skip private runtime records before either view measures its rows. Never
-- match arbitrary prose: a user may be explaining a system or XML example.
local function publicRows(j, clean)
	local result, tools = {}, false
	for _, row in ipairs(j.rows or {}) do
		local role, d = string.lower(row.role), row.detail or {}
		-- A wait receipt can be on another page than its settled opener.
		if role == "tool" and (d.tool or {}).ask_receipt then continue end
		-- Interactive Ask lives in the composer until the settlement arrives.
		if role == "tool" and (d.name or (d.tool or {}).name) == "ask"
			and not (d.ask or (d.tool or {}).ask) and d.complete == false then continue end
		-- Remove failed receipts before folding so unfolding a clean turn cannot
		-- reveal one. Retain independent artifacts and the original Full record.
		local state = if clean and role == "tool" then toolState(d) else nil
		if prompt(role) then tools = false end
		if state == "running" then tools = true end
		if (state == "failed" or state == "running") and not row.html_report then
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
	return events.project(result, clean), tools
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
			rows[i].skip_duration = true
		end
		if prompt(role) then atEnd = true
		elseif not (row.event and row.event.full_only) then atEnd = false end
	end
	return final
end

-- The last assistant packet can be a follow-up check. Links, documents and
-- attachments in earlier replies belong to the conversation in either mode.
local function hasOutput(text, root)
	if not text then return false end
	if text:find("](", 1, true) or text:find("https?://") or text:find("file://", 1, true) then return true end
	if text:find("~/", 1, true) or text:match("/[^%s]+%.%w") then return true end
	for _, quote in ipairs({"`", "'", '"'}) do
		for path in text:gmatch(quote .. "([^" .. quote .. "\n]+)" .. quote) do
			if #path <= 4096 and require("@app/screens/chat/file_links").resolve(path, root) then return true end
		end
	end
	return false
end

local function canFold(row, root)
	local role, d = string.lower(row.role), row.detail or {}
	if row.trace or d.ask or row.html_report or (d.files and #d.files > 0) then return false end
	if role ~= "tool" and row.images and #row.images > 0 then return false end
	if row.event then return row.event.full_only end
	if role == "assistant" then return not d.command and not hasOutput(row.text, root) end
	if role ~= "tool" then return false end
	local name = d.name or (d.tool or {}).name
	return toolState(d) ~= "visible" and name ~= "applet" and name ~= "user_response"
end

function M.rows(j, scope, reveal)
	local clean = M.enabled(j, scope)
	local rows, tools = publicRows(j, clean)
	local final = finalReplies(rows, j.running)
	-- Full has no work disclosures. Keep the per-turn timeline on its answer.
	if not clean then
		if reveal then return false end
		return rows, false
	end
	local open = unfolded:get()
	-- Project a completed turn once. In particular, an Ask or an exported
	-- file is a visible row within the turn, not a new turn boundary.
	local result, first = {}, 1
	local function emit(last)
		for k = first, last do
			if M.visible(rows[k]) then table.insert(result, rows[k]) end
		end
	end
	for i, row in ipairs(rows) do
		if prompt(string.lower(row.role)) then
			emit(i)
			first = i + 1
		elseif final[i] then
			local d, trace = row.detail or {}, row.trace
			local duration = (d.stats or {}).duration_secs or d.observed_turn_secs
			local fold, start, count, receipt = {}, nil, 0, false
			for k = first, i - 1 do
				if canFold(rows[k], j.working_dir) then
					start = start or k
					fold[k], count = true, count + 1
					if ((rows[k].detail or {}).tool or {}).id then receipt = true end
				end
			end
			if start and (trace or duration or receipt) then
				local id = (trace and trace.turn) or row.id
				local key = ui.json.encode({scope or j.session_id, id})
				local expanded = open[key] ~= nil
				for k = first, i - 1 do
					if k == start then
						table.insert(result, { id = "work:" .. key, role = "work", text = "", trace = trace,
							work = {id=id, key=key, expanded=expanded, count=count,
								duration_ms=if duration then duration * 1000 else nil} })
					end
					if expanded or (not fold[k] and M.visible(rows[k])) then
						table.insert(result, rows[k])
					elseif fold[k] and reveal and rows[k].id == reveal then
						M.toggle_work(key)
						return true
					end
				end
				row = table.clone(row)
				row.trace, row.skip_duration = nil, true
			else
				emit(i-1)
			end
			table.insert(result, row)
			first = i + 1
		end
	end
	if reveal then return false end
	emit(#rows)
	local active = j.online and j.running and not j.has_decisions and #(j.decisions or {}) == 0
	return result, true, if active then (if tools then "Running tools" else "Working") else nil
end

local function set(enabled, peer)
	local s = desktop:peek()
	local j, scope = s.j, s.bookmark_key
	if peer then
		local pane = (s.peers or {})[peer]
		if not pane or not pane.online then return end
		j, scope = pane.view, pane.bookmark
	elseif shared.shown:peek() ~= scope then return end
	if not j or (not peer and not j.online) or not j.session_id or not scope then return end
	if M.enabled(j, scope) == enabled or limited(j) then return end
	if enabled then
		-- Re-selecting Clean is an explicit request for the compact view.
		local open = table.clone(unfolded:peek())
		for key, owner in pairs(open) do
			if owner == scope then open[key] = nil end
		end
		unfolded:set(open)
	end
	clean:set_key({scope}, enabled)
	if j.clean then
		-- Older restored tabs may only hold a server-filtered page. Keep the
		-- server mode selected until a complete page actually replaces it.
		local function restore()
			local current = desktop:peek()
			if current.bookmark_key ~= scope or not current.j.online or not current.j.clean then return end
			ui.invoke("astra", { token = current.token, op = "command", arg = {
				kind = "clean", enabled = false,
				anchor = if shared.shown:peek() == scope then (shared.anchor:peek() or {}).id else nil,
			} })
		end
		if peer then ui.after(0, restore) else restore() end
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
			on_click = function() set(enabled, peer) end,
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
