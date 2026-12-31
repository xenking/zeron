-- Tool text is data. Resolve only an existing task or result in the current session.
local ds = require("@ds")
local Menu = require("@ds/menu")
local Report = require("@app/screens/chat/tool_report")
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
    local raw = (d.tool or {}).input or d.input
    if type(raw) == "string" then
        local valid, value = pcall(ui.json.decode, raw)
        if valid then return value end
    end
    return raw
end

local function failed(step)
    return step.status == "error" or step.status == "interrupted" or step.status == "failed"
end

local function clock(ms)
    if not ms then return "" end
    local ok, label = pcall(os.date, "%H:%M:%S", math.floor(ms / 1000))
    return if ok and label then label else ""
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

function M.summary(row, tasks, expanded)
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
    local title = name
    if type(intent) == "string" and intent ~= "" then
        title ..= " · " .. string.gsub(intent, "%s+", " ")
    end
    if name == "bg" and type(args) == "table" and type(args.task_id) == "string" then
        for _, task in ipairs(tasks or {}) do
            if args.task_id and task.task_id == args.task_id then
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
    elseif d.complete or tool.id then title ..= " · done" end
    if running > 0 then title ..= " · " .. running .. " running" end
    if tool.duration_ms then title ..= " · " .. tool.duration_ms .. " ms"
    elseif d.observed_ms then title ..= " · ~" .. d.observed_ms .. " ms" end
    local time = clock(row.timestamp_ms)
    return if time == "" then title else title .. " · " .. time
end

-- A tool name is an identity. Only Jcode's own namespaces are aliases.
local icons = {
    read = "file-code", read_result = "document", edit = "pen", multiedit = "pen", replace = "pen",
    write = "pen-new-square", patch = "file-diff", apply_patch = "file-diff",
    list = "folder", ls = "folder", list_dir = "folder", glob = "search", grep = "search",
    find = "search", agentgrep = "search", session_search = "search", conversation_search = "search",
    websearch = "global", webfetch = "global", browser = "global", gmail = "inbox",
    exec = "terminal", test = "action-test", bash = "terminal", shell = "terminal", run = "terminal",
    node_repl = "terminal", codemode = "file-code", batch = "list", bg = "clock-circle",
    mcp = "plug-circle", mcp_call = "plug-circle", mcp_search = "plug-circle",
    swarm = "users-group-rounded", todo = "checklist", ask = "chat-round-line",
    send_message = "chat-round-line", memory = "lightbulb-minimalistic", skill_manage = "widget",
    schedule = "calendar", schedule_ambient = "calendar", panel = "split-columns", side_panel = "split-columns",
    imagegen = "gallery", image_gen = "gallery", ["image_gen.imagegen"] = "gallery",
    open = "arrow-up-right", desktop = "monitor", computer = "monitor", macos_computer_use = "monitor",
}

local function nameOf(name)
    return (string.gsub(string.match(name or "Tool", "^%s*(.-)%s*$"), "^functions%.", ""))
end

local function iconOf(name)
    local server = string.match(name, "^mcp__(.-)__.+") or string.match(name, "^mcp:([^:]+):.+")
    if server == "node_repl" or server == "node-repl" or string.match(name, "^node_repl%..+") then
        return icons.node_repl
    end
    if server and server ~= "" then return icons.mcp end
    return icons[name] or "command"
end

function M.filename(path)
    if type(path) ~= "string" or #path > 4096 or string.find(path, "://", 1, true)
        or string.find(path, "[%c?=;|<>$\96#]") then return nil end
    local name = string.match(path, "([^/\\]+)[/\\]*$")
    return if name and name ~= "." and name ~= ".." and #name <= 255 then name else nil
end

-- Keep pasted commands and paths in the disclosure. For shell tools show
-- only the executable, never the argument string.
local function intent(value)
    if type(value) ~= "string" or #value > 384 or not string.find(value, "%S")
        or string.find(value, "[%c/\\?=;|<>$\96#@{}]") or string.find(value, "%-%-")
        or string.match(value, "^[%u%d_]+$") then return nil end
    local lower = string.lower(value)
    for _, word in ipairs({"password", "secret", "bearer ", "token ", "api_key", "api key", "private_key"}) do
        if string.find(lower, word, 1, true) then return nil end
    end
    return (string.gsub(value, "%s+", " "))
end

local function subject(name, args)
    local icon = icons[name]
    if name == "read" or icon == "pen" or name == "write" or icon == "file-diff" or icon == "folder" then
        return M.filename(args.file_path or args.path)
    elseif name == "read_result" then
        local select = args.select
        if type(select) == "table" and (select.kind == "lines" or select.kind == "bytes") then
            local n = if type(select.offset) == "number" then select.offset else 0
            return if select.kind == "lines" then "Lines from " .. (n + 1) else "Bytes from " .. n
        end
        return "Stored result"
    elseif icon == "terminal" or name == "test" then
        local command = args.command or args.cmd
        if type(command) == "string" then
            local exe = string.match(command, "^%s*([%l][%l%d%.+%-]*)%s") or string.match(command, "^([%l][%l%d%.+%-]*)$")
            if exe and #exe <= 32 then return exe end
        end
    end
    return nil
end

local function title(name, args)
    if type(args) ~= "table" then return "" end
    local label, target = intent(args.intent), subject(name, args)
    if label and target and not string.find(label, target, 1, true) then return label .. " · " .. target end
    return label or target or intent(args.action) or ""
end

-- A hint for legacy wrappers with no intent and no recorded steps. These
-- names are not execution receipts. Never display the script or infer status.
local function scriptLabel(args)
    if type(args) ~= "table" or type(args.code) ~= "string" then return "" end
    local seen, names = {}, {}
    for name in string.gmatch(string.sub(args.code, 1, 8192), "%f[%a_]tools%.([%a_][%w_]*)%s*%(") do
        if icons[name] and not seen[name] then
            table.insert(names, name)
            seen[name] = true
            if #names == 3 then break end
        end
    end
    return if #names > 0 then table.concat(names, " + ") else "Run script"
end

local function receipt(step)
    local name = nameOf(step.tool)
    local args = {intent = step.intent, action = step.action}
    local field = step.subject or {}
    if field.key then args[field.key] = field.value
    elseif name == "bash" then args.command = step.preview end
    local label = title(name, args)
    if label == "" then label = intent(step.target) or "" end
    return {name = name, icon = iconOf(name), title = label, failed = failed(step),
        running = step.status == "running", ms = step.duration_ms, start = step.started_at_ms}
end

function M.presentation(row, tasks)
    local d = row.detail or {}
    local tool, info = d.tool or {}, calls(row)
    local name, args = nameOf(d.name or tool.name), input(row)
    local label, icon = title(name, args), iconOf(name)
    local path = if type(args) == "table" then args.file_path or args.path else nil
    if name == "read" and type(path) == "string" and string.match(path, "[/\\]$") then icon = "folder" end
    local steps, failures = info.codemode_calls or {}, 0
    local running = d.complete == false
    for _, step in ipairs(steps) do
        if failed(step) then failures += 1 end
        if step.status == "running" then running = true end
    end
    local error = failures > 0 or d.failed or d.error ~= nil or tool.is_error
        or info.codemode_status == "error" or info.codemode_status == "interrupted"
    local count = #steps + (info.codemode_calls_omitted or 0)
    if label == "" and #steps > 0 then
        local first = receipt(steps[1])
        label = first.name .. (if first.title == "" then "" else " " .. first.title)
    elseif label == "" and (name == "exec" or name == "codemode") then
        label = scriptLabel(args)
    end
    if name == "bg" and type(args) == "table" then
        for _, task in ipairs(tasks or {}) do
            if args.task_id and task.task_id == args.task_id then
                label = (if label == "" then "" else label .. " · ") .. "job " .. task.status .. jobTime(task)
                break
            end
        end
    end
    local state = if count > 0 then count .. (if count == 1 then " call" else " calls") else ""
    if error or running then
        if state ~= "" then state ..= " · " end
        state ..= if failures > 0 then failures .. " failed" elseif error then "failed" else "running"
    end
    local ms = tool.duration_ms or d.observed_ms
    local start = d.exec_ms or (row.timestamp_ms and row.timestamp_ms - (ms or 0))
    return {name = name, icon = icon, title = label, file = M.filename(path), failed = error, running = running,
        state = state, ms = ms, observed = tool.duration_ms == nil, start = start}
end

local function metric(id, value)
    return ui.show(function() return value() ~= "" end, function()
        return ui.text {value, id = id, literal = true, text_size = "$font.size.xs",
            tabular = true, shrink = 0, color = "$text.tertiary"}
    end)
end

-- Both top-level calls and receipts use the same compact identity and clocks.
function M.header(id, item, toggle, open, extra)
    local function ink()
        local x = item:get()
        return if x.failed then "$danger" elseif x.running then "$accent" else "$success"
    end
    local function label()
        local x = item:get()
        return (if open() then "Collapse " else "Show result · ") .. x.name
            .. (if x.title == "" then "" else " " .. x.title)
            .. (if x.state and x.state ~= "" then " · " .. x.state else "")
    end
    return ui.row {w_full = true, min_w = 0, items = "center", gap = "$space.2", shrink = 0,
        ui.button {id = "tool-result-" .. id, h = 26, min_w = 0, max_w = 148, px = 0, py = 0,
            items = "center", cursor = "pointer", gap = "$space.1", bg = "#00000000", hover = {bg = "$hover"},
            label = label, expanded = open, on_click = toggle,
            ds.Icon {name = function() return if open() then "alt-arrow-down" else "alt-arrow-right" end,
                size = 12, color = "$text.secondary"},
            ui.row {h = 20, min_w = 0, px = "$space.2", gap = "$space.1", items = "center",
                rounded = "$radius.lg", bg = "$zeron.secondary.bg",
                ds.Icon {name = function() return item:get().icon end, size = 13, color = "$text.secondary"},
                ds.Icon {name = function()
                    local x = item:get()
                    return if x.failed then "close" elseif x.running then "status-working" else "check"
                end, size = 11, color = ink},
                ui.text {function() return item:get().name end, font = "$font.mono", text_size = "$font.size.xs",
                    min_w = 0, truncate = true, literal = true, color = "$text.secondary"},
            },
        },
        ui.row {grow = 1, basis = 0, min_w = 0, items = "center", cursor = "pointer", on_click = toggle,
            ui.text {function() return item:get().title end, literal = true, text_size = "$font.size.sm",
                min_w = 0, truncate = true, color = "$text.primary"},
        },
        extra,
        ui.show(function() return (item:get().state or "") ~= "" end, function()
            return ui.text {function() return item:get().state or "" end, text_size = "$font.size.xs",
                min_w = 0, truncate = true, color = function() return if item:get().failed then "$danger" else "$text.secondary" end}
        end),
        metric("tool-duration-" .. id, function()
            local x = item:get()
            if not x.ms then return "" end
            return (if x.observed then "~" else "") .. (if x.ms < 1000 then x.ms .. " ms" else string.format("%.1f s", x.ms / 1000))
        end),
        metric("tool-clock-" .. id, function() return clock(item:get().start) end),
    }
end

local function mono(value, id)
    return ui.text {value, id=id, shrink=0, literal=true, font="$font.mono", text_size="$font.size.sm",
        line_height="$font.line.md", color="$text.primary", w_full=true, min_w=0, wrap=true, selectable=true}
end

local function receipts(now, report)
    local id = now:peek().id
    return ui.each(ui.computed(function()
        return report:get().calls
    end), function(_, index, item)
        local info = ui.computed(function() return receipt(item:get()) end)
        local open = ui.use_state(false)
        local function detail()
            local x, parts = item:get(), {}
            local field = x.subject or {}
            if field.value then table.insert(parts, (field.key or "Value") .. ": " .. field.value) end
            if x.preview and x.preview ~= field.value then table.insert(parts, x.preview) end
            return table.concat(parts, "\n")
        end
        local function diagnostic()
            local msg = item:get().diagnostic
            return if msg and not string.find(now:get().text or "", msg, 1, true) then msg else ""
        end
        return ui.column {w_full=true, shrink=0,
            M.header(id .. "-call-" .. index, info, function() open:toggle() end, function() return open:get() end),
            ui.show(function() return diagnostic() ~= "" end, function() return text(diagnostic, "danger") end),
            ui.show(function() return open:get() and detail() ~= "" end, function() return mono(detail) end),
        }
    end, {w_full=true})
end

local function actions(id, copy, link, source, toggle, raw)
    local menu = ui.use_state(false)
    local function action(label, icon, click)
        return Menu.Row {label=label, icon=icon, role="button", on_click=function()
            menu:set(false)
            click()
        end}
    end
    return ui.popover(Menu.panel {
        open=menu, placement={side="bottom",align="end",offset=4}, w=195,
        anchor=ds.IconButton {id="tool-actions-" .. id, icon="more-horizontal", size="sm", tone="quiet",
            label="Tool actions", tooltip="Tool actions", on_click=function() menu:toggle() end},
        build=function()
            return ui.column {w_full=true, p="$space.1",
                action("Copy result","copy",copy),
                ui.show(function() return link() ~= nil end,function()
                    return action("Copy result link","paperclip",function()
                        local ref = link()
                        if ref then ui.clipboard.write(ref.handle) end
                    end)
                end),
                ui.show(function() return source() ~= "" end,function()
                    return action("Copy source","file-code",function() ui.clipboard.write(source()) end)
                end),
                action(if raw:peek() then "Formatted output" else "Raw output","document",toggle),
            }
        end,
    })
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
        return if full:get() or row.role ~= "tool" then row.text or "" else Report.body(row)
    end
    local function chips()
        local items = {}
        for i, x in ipairs(calls(now:get()).codemode_calls or {}) do
            if i > 6 then break end
            table.insert(items, {id=tostring(i)..x.status..x.tool, tool=x.tool, failed=failed(x)})
        end
        return items
    end
    local id = now:peek().id
    local arguments = ui.use_state(false)
    local args = ui.computed(function() return input(now:get()) end)
    local function source()
        local value = args:get()
        if type(value) ~= "table" then return "" end
        local src = value.code or value.script or value.source or value.js or value.command or value.cmd
        return if type(src) == "string" then src else ""
    end
    local function fields()
        local value = args:get()
        if type(value) == "string" then return value end
        if type(value) ~= "table" then return ui.json.encode(value) end
        local parts = {}
        for key, v in pairs(value) do
            local item = if type(v) == "string" then v else ui.json.encode(v)
            table.insert(parts, tostring(key) .. (if string.find(item, "\n", 1, true) then "\n" else "  ") .. item)
        end
        table.sort(parts)
        return table.concat(parts, "\n")
    end
    local function link()
        return if allowed() then now:get().result_ref else nil
    end
    local function copy() ui.clipboard.write(output(now:peek())) end
    local function toggleRaw() full:toggle() end
    local function disclosure()
        return ui.show(function()
            local value = args:get()
            return value ~= nil and (type(value) ~= "table" or next(value) ~= nil)
        end, function()
            local function label() return if source() ~= "" then "Source" else "Arguments" end
            return ui.button {id="tool-arguments-" .. id, label=label, expanded=arguments,
                h=22, px="$space.1", gap="$space.1", items="center", cursor="pointer",
                bg="#00000000", hover={bg="$hover"}, rounded="$radius.sm", on_click=function() arguments:toggle() end,
                ds.Icon {name=function() return if arguments:get() then "alt-arrow-down" else "alt-arrow-right" end,
                    size=12, color="$text.secondary"},
                ui.text {label, text_size="$font.size.xs", color="$text.secondary"},
            }
        end)
    end
    local function content()
        local report = ui.computed(function()
            local row = now:get()
            local d = row.detail or {}
            return Report.display(row, nameOf(d.name or (d.tool or {}).name), (expanded() or {}).text)
        end)
        local function displayed()
            return if full:get() then output(now:get()) else report:get().text
        end
        local function metadata()
            local d, parts = now:get().detail or {}, {}
            local ms = (d.tool or {}).duration_ms
            if not inline and (d.name or (d.tool or {}).name) == "bg" then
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
            return if message and not string.find(row.text or "", message, 1, true) then message else ""
        end
        local body = ui.column {w_full=true, min_w=0, shrink=0, gap="$space.1",
            ui.show(arguments, function() return mono(fields) end),
            receipts(now, report),
            ui.show(function() return (calls(now:get()).codemode_calls_omitted or 0) > 0 end,function()
                return text(function() return "Call details omitted by Jcode · " .. (calls(now:get()).codemode_calls_omitted or 0) end)
            end),
            ui.show(function() return err() ~= "" end,function() return text(err,"danger") end),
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
            ui.show(function() return displayed() ~= "" end, function()
                return ui.column {w_full=true, shrink=0, bg="$zeron.secondary.bg", rounded="$radius.md", p="$space.2",
                    mono(displayed, "tool-text-" .. id)}
            end),
            ui.show(function() return metadata() ~= "" end,function() return text(metadata, "tertiary") end),
        }
        if not inline then return body end
        -- Leave controls outside the scroll view. The content must retain its
        -- intrinsic height so a long result scrolls instead of shrinking its siblings.
        return ui.scroll {id="tool-output-" .. id, w_full=true, min_w=0, shrink=0, max_h=280, fade={8, 10}, fade_overflow=true, body}
    end
    return ui.column {w_full=true, min_w=0, gap="$space.1", pl=if inline then "$space.4" else nil,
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
        ui.row {w_full=true, gap="$space.1", flex_wrap=true, items="center", shrink=0,
            if inline then disclosure() else ui.show(tool,function()
                return c.button(function() return if open:get() then "Collapse" else "Show result" end,
                    function() open:toggle() arguments:set(false) full:set(false) stored:set(nil) end, "secondary")
            end),
            if inline then nil else ui.show(function() return not tool() or open:get() end,function()
                return c.button("Copy result", copy)
            end),
            ui.show(function() return open:get() and link() ~= nil end, function()
                return ui.row {gap="$space.1",flex_wrap=true,
                    ui.show(function() return ((now:get().result_ref or {}).bytes or 0) <= 1048576 end, function()
                        return c.button(function()
                            local data = expanded() or {}
                            if data.loading then return "Loading…" end
                            return if data.text then "Show preview" else "Open stored result"
                        end, inspect)
                    end),
                    if inline then nil else c.button("Copy result link",function()
                        local ref = link()
                        if ref then ui.clipboard.write(ref.handle) end
                    end)}
            end),
            if inline then nil else ui.show(function()
                return tool() and open:get() and not (expanded() or {}).text and #Report.body(now:get()) < #now:get().text
            end, function()
                return c.button(function()
                    if full:get() then return "Report only" end
                    return if now:get().result_ref then "Show receipt" else "Full output"
                end, toggleRaw)
            end),
            if turn then ui.show(function() return now:get().turn_diff == true end, function()
                return c.button("Turn diff",turn)
            end) else nil,
            if inline then ui.div {grow=1, min_w=0} else nil,
            if inline then actions(id, copy, link, source, toggleRaw, full) else nil,
        },
        ui.show(function() return not tool() or open:get() end, function()
            if not tool() then return text(function() return output(now:get()) end, "primary") end
            return ui.column {w_full=true, min_w=0, shrink=0, gap="$space.1",
                content(),
                if inline then nil else ui.show(function() return args:get() ~= nil end, function()
                    return ui.row {w_full=true, gap="$space.1", flex_wrap=true,
                        ui.show(function()return source() ~= "" end,function()
                            return c.button("Copy source",function() ui.clipboard.write(source()) end)
                        end),
                        c.button(function() return if arguments:get() then "Hide arguments" else "Show arguments" end,
                            function() arguments:toggle() end),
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
