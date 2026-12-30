-- Tool text is data. Resolve only an existing task or result in the current session.
local ds = require("@ds")
local desktop = ui.shared("astra", {})
local M = {}

local function text(value, tone)
    return ds.Text {value, style="caption", tone=tone or "secondary", wrap=true, w_full=true, selectable=true}
end

local function calls(row)
    local d = row.detail or {}
    return d.receipts or d.tool or {}
end

local function input(row)
    local d = row.detail or {}
    if d.tool then return d.tool.input end
    if type(d.input) == "string" then
        local valid, value = pcall(ui.json.decode, d.input)
        if valid then return value end
    end
    return d.input
end
M.input = input

local function failed(step)
    return step.status == "error" or step.status == "interrupted"
end

local function clock(ms)
    if not ms then return "" end
    local ok, label = pcall(os.date, "%H:%M:%S", math.floor(ms / 1000))
    return if ok and label then " · " .. label else ""
end

local function jobTime(task)
    if not task.duration_secs then return "" end
    return string.format(" · %.1f s", task.duration_secs)
end

-- Whole-turn time includes the tools. A local interval starts only at
-- acceptance and must remain distinguishable from a server measurement.
function M.turn(detail)
    local stats = detail.stats or {}
    local seconds = stats.duration_secs or detail.observed_turn_secs
    local label
    if type(seconds) == "number" and seconds >= 0 then
        label = (if stats.duration_secs then "Turn " else "Observed ") .. string.format("%.1f s", seconds)
    end
    if type(stats.tool_calls) == "number" and stats.tool_calls > 0 then
        label = (if label then label .. " · " else "") .. stats.tool_calls
            .. (if stats.tool_calls == 1 then " tool call" else " tool calls")
    end
    return label
end

function M.summary(row, tasks, expanded, filename)
    local d = row.detail or {}
    local tool = d.tool or {}
    local info = calls(row)
    local steps = info.codemode_calls or {}
    local failures, running = 0, 0
    for _, step in ipairs(steps) do
        if failed(step) then failures += 1 end
        if step.status == "running" then running += 1 end
    end
    local name = d.name or tool.name or "Tool"
    -- Intent is free text. It can include a command or its arguments.
    local args = if expanded or name == "bg" then input(row) else nil
    local intent = if expanded and type(args) == "table" then args.intent else nil
    local title = if filename then name .. " " .. filename else name
    if type(intent) == "string" and intent ~= "" then
        title ..= " · " .. string.gsub(intent, "%s+", " ")
    end
    if name == "bg" and type(args) == "table" and type(args.task_id) == "string" then
        for _, task in ipairs(tasks or {}) do
            if task.task_id == args.task_id then
                local issue = if d.failed or tool.is_error then " · query failed" else ""
                return title .. " · job " .. task.status .. jobTime(task) .. issue
            end
        end
    end
    local count = #steps + (info.codemode_calls_omitted or 0)
    if count > 0 then title ..= " · " .. count .. (if count == 1 then " call" else " calls") end
    if failures > 0 then title ..= " · " .. failures .. " failed"
    elseif tool.is_error or d.failed or d.error or info.codemode_status == "error" or info.codemode_status == "interrupted" then title ..= " · failed"
    elseif d.complete == false and running == 0 then title ..= " · running"
    elseif (d.complete or tool.id) and (expanded or not filename) then title ..= " · done" end
    if running > 0 then title ..= " · " .. running .. " running" end
    if tool.duration_ms then title ..= " · " .. tool.duration_ms .. " ms"
    elseif d.observed_ms then title ..= " · ~" .. d.observed_ms .. " ms" end
    return title .. clock(row.timestamp_ms)
end

-- The server may append a Code Mode receipt after the report. The boundary
-- is a byte count. Never guess from a line of output matching a footer.
local function body(row)
    local raw = row.text or ""
    local n = calls(row).report_body_bytes
    if type(n) == "number" and n >= 0 and n < #raw then
        local nextByte = string.byte(raw, n + 1)
        if nextByte < 128 or nextByte >= 192 then return string.sub(raw, 1, n) end
    end
    return raw
end

local function receipts(now)
    return ui.each(ui.computed(function()
        return calls(now:get()).codemode_calls or {}
    end), function(_, index, item)
        return text(function()
            local x = item:get()
            local goal = x.intent or (x.subject or {}).value or x.target or x.action
            local diagnostic = x.diagnostic
            return tostring(index) .. ". " .. x.tool .. (if goal then " · " .. goal else "")
                .. " · " .. x.status .. " · " .. tostring(x.duration_ms) .. " ms" .. clock(x.started_at_ms)
                .. (if diagnostic and not string.find(now:get().text, diagnostic, 1, true) then " · " .. diagnostic else "")
        end)
    end, {w_full=true})
end

function M.detail(c, now, turn, inline)
    local open, full = ui.use_state(inline == true), ui.use_state(false)
    local function tool() return now:get().role == "tool" end
    local original = desktop:peek()
    local owner, host, session = original.token, original.j.host_id, original.j.session_id
    local stored, sequence = ui.use_state(nil), ui.use_state(0)
    local function allowed()
        local s = desktop:get()
        return (host or s.j.local_owner) and s.token == owner and s.j.host_id == host and s.j.session_id == session
            and s.j.online and not s.j.read_only and not s.managed
    end
    local function expanded()
        local page, row = stored:get(), now:get()
        return if page and allowed() and page.id == row.id and page.handle == (row.result_ref or {}).handle
            then page else nil
    end
    ui.effect(function()
        if stored:get() and not expanded() then stored:set(nil) end
    end)
    local function inspect()
        local row = now:peek()
        if not allowed() or not row.result_ref then return end
        local previous = expanded() or {}
        if previous.loading then return end
        if previous.text then stored:set(nil) return end
        local handle = row.result_ref.handle
        local ticket = sequence:peek() + 1
        sequence:set(ticket)
        stored:set({id=row.id, handle=handle, loading=ticket})
        local function finish(value)
            if open:peek() and (expanded() or {}).loading == ticket then
                stored:set({id=row.id, handle=handle, text=value})
            end
        end
        ui.call("jcode.stored_result", {token=owner, host=host, session=session, id=row.id, handle=handle})
            :after(finish, function() finish(nil) end)
    end
    local function output(row)
        local data = expanded()
        if data and data.text then return data.text end
        return if full:get() or row.role ~= "tool" then row.text else body(row)
    end
    local function chips()
        local items = {}
        for i, x in ipairs(calls(now:get()).codemode_calls or {}) do
            if i > 6 then break end
            table.insert(items, {id=tostring(i)..x.status..x.tool, tool=x.tool, failed=failed(x)})
        end
        return items
    end
    return ui.column {w_full=true, gap="$space.2",
        if inline then nil else ui.show(tool, function()
            return ui.column {w_full=true, gap="$space.1",
                text(function() return M.summary(now:get(), (c.j().background or {}).tasks, open:get()) end, "primary"),
                ui.show(function() return not open:get() and #chips() > 0 end, function()
                    return ui.row {w_full=true, flex_wrap=true, gap="$space.1",
                        ui.each(ui.computed(chips),function(x)
                            return ds.Badge {x.tool, max_w=124, tone=if x.failed then "danger" else "neutral",
                                icon=if x.failed then "status-failed" else nil}
                        end,{key=function(x)return x.id end}),
                    }
                end),
            }
        end),
        ui.row {w_full=true, gap="$space.1", flex_wrap=true,
            if inline then nil else ui.show(tool,function()
                return c.button(function() return if open:get() then "Collapse" else "Show result" end,
                    function() open:toggle() full:set(false) stored:set(nil) end, "secondary")
            end),
            ui.show(function() return not tool() or open:get() end,function()
                return c.button("Copy result", function() ui.clipboard.write(output(now:peek())) end)
            end),
            ui.show(function() return open:get() and now:get().result_ref ~= nil and allowed() end, function()
                return ui.row {gap="$space.1",flex_wrap=true,
                    ui.show(function() return ((now:get().result_ref or {}).bytes or 0) <= 1048576 end, function()
                        return c.button(function()
                            local data = expanded() or {}
                            if data.loading then return "Loading…" end
                            return if data.text then "Show preview" else "Open stored result"
                        end, inspect)
                    end),
                    c.button("Copy result link",function()
                        local link = now:peek().result_ref
                        if allowed() and link then ui.clipboard.write(link.handle) end
                    end)}
            end),
            ui.show(function() return tool() and open:get() and not (expanded() or {}).text and #body(now:get()) < #now:get().text end, function()
                return c.button(function()
                    if full:get() then return "Report only" end
                    return if now:get().result_ref then "Show receipt" else "Full output"
                end,
                    function() full:toggle() end)
            end),
            if turn then ui.show(function() return now:get().turn_diff == true end, function()
                return c.button("Turn diff",turn)
            end) else nil,
        },
        ui.show(function() return not tool() or open:get() end, function()
            local arguments = ui.use_state(false)
            local function metadata()
                local row = now:get()
                local d, parts = row.detail or {}, {}
                local ms = (d.tool or {}).duration_ms
                if (d.name or (d.tool or {}).name) == "bg" then
                    if ms then table.insert(parts,"Invocation " .. ms .. " ms")
                    elseif d.observed_ms then table.insert(parts,"Observed " .. d.observed_ms .. " ms") end
                end
                if d.tokens then
                    table.insert(parts, "Estimated tokens · " .. d.tokens.arguments .. " in · " .. d.tokens.result .. " out")
                end
                return table.concat(parts,"\n")
            end
            local function err()
                local row = now:get()
                local message = (row.detail or {}).error
                return if message and not string.find(row.text, message, 1, true) then message else ""
            end
            return ui.column {w_full=true, gap="$space.2",
                ui.show(tool, function()
                    return ui.column {w_full=true, gap="$space.1",
                        receipts(now),
                        ui.show(function() return (calls(now:get()).codemode_calls_omitted or 0) > 0 end,function()
                            return text(function() return "Call details omitted by Jcode · " .. (calls(now:get()).codemode_calls_omitted or 0) end)
                        end),
                        ui.show(function() return metadata() ~= "" end,function() return text(metadata) end),
                        ui.show(function() return err() ~= "" end,function() return text(err,"danger") end),
                    }
                end),
                ui.show(function()
                    local ref, page = now:get().result_ref, expanded()
                    return ref ~= nil and (not allowed() or ref.bytes > 1048576
                        or (page ~= nil and not page.text and not page.loading))
                end, function()
                    return text(function()
                        if not allowed() then return "Stored output requires access to the original session." end
                        if ((now:get().result_ref or {}).bytes or 0) > 1048576 then return "Preview only · Stored result exceeds 1 MiB." end
                        return "Full output unavailable for this session."
                    end)
                end),
                text(function() return output(now:get()) end, "primary"),
                ui.show(function() return tool() and input(now:get()) ~= nil end, function()
                    local function source()
                        local args = input(now:get())
                        if type(args) ~= "table" then return "" end
                        local value = args.code or args.script or args.source or args.js or args.command
                        return if type(value) == "string" then value else ""
                    end
                    return ui.column {w_full=true, gap="$space.1",
                        ui.row {w_full=true, gap="$space.1", flex_wrap=true,
                            ui.show(function()return source() ~= "" end,function()
                                return c.button("Copy source",function() ui.clipboard.write(source()) end)
                            end),
                            c.button(function() return if arguments:get() then "Hide arguments" else "Show arguments" end,
                                function() arguments:toggle() end),
                        },
                        ui.show(function()return not arguments:get() and source() ~= "" end,function()return text(source) end),
                        ui.show(arguments,function()
                            return text(function()
                                local row = now:get()
                                local raw = (row.detail or {}).input
                                return if type(raw) == "string" then raw else ui.json.encode(input(row))
                            end)
                        end),
                    }
                end),
            }
        end),
    }
end

function M.tasks(c)
    return ui.each(ui.computed(function()
        local rows = {}
        for _, task in ipairs((c.j().background or {}).tasks or {}) do
            table.insert(rows, {key=c.state:get().token .. "/" .. task.task_id, task=task})
        end
        return rows
    end),function(entry, _, current)
        local task = entry.task
        local function allowed()
            return not c.state:get().managed and not c.j().read_only and c.has("background_tasks_v1")
        end
        local function output()
            local o = (c.j().background or {}).output
            return if allowed() and o and o.task_id == task.task_id then o else nil
        end
        return ui.column {w_full=true, gap="$space.1",
            text(function()
                local t = current:get().task
                return t.label .. " · " .. t.status .. (if t.exit_code then " · exit " .. t.exit_code else "")
                    .. jobTime(t) .. (if t.started_at then " · " .. t.started_at else "")
            end),
            ui.show(allowed,function()
                return c.button("View task output", function()c.cmd("task_output", {task_id=task.task_id})end)
            end),
            ui.show(function() return output() ~= nil end,function()
                return ui.column {w_full=true, gap="$space.1",
                    ui.show(function() return (output() or {}).truncated == true end,function()
                        return text("Truncated · only the latest output is available")
                    end),
                    c.button("Copy task output",function()
                        local o = output()
                        if o then ui.clipboard.write(o.tail) end
                    end),
                    text(function() return (output() or {}).tail or "" end),
                }
            end),
        }
    end, {key=function(x)return x.key end, w_full=true})
end
return M
