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
    agent = "bot", subagent = "bot", swarm = "users-group-rounded", todo = "checklist", ask = "chat-round-line",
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
            if exe and #exe <= 32 then
                return exe .. (if string.match(command, "^%s*%S+%s+%S") then " …" else "")
            end
        end
    end
    return nil
end

local function title(name, args, running, requested)
    if type(args) ~= "table" then return "" end
    local label = intent(args.intent)
    if label then return label end
    local target = subject(name, args)
    if not target then return intent(args.action) or "" end
    if name == "read_result" then return target end
    local icon = icons[name]
    if icon == "terminal" or name == "test" then
        return (if requested then "Run " elseif running then "Running " else "Ran ") .. target
    elseif icon == "pen" or icon == "file-diff" then
        return (if requested then "Edit " elseif running then "Editing " else "Edited ") .. target
    elseif name == "write" then
        return (if requested then "Write " elseif running then "Writing " else "Wrote ") .. target
    elseif icon == "folder" then
        return (if requested then "List " elseif running then "Listing " else "Listed ") .. target
    end
    return (if running then "Reading " else "Read ") .. target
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
    local args = table.clone(step.input or {})
    args.intent, args.action = step.intent or args.intent, step.action or args.action
    local field = step.subject or {}
    if field.key then args[field.key] = args[field.key] or field.value
    elseif name == "bash" and not args.command then args.command = step.preview end
    local label = title(name, args, step.status == "running", step.requested or failed(step))
    if label == "" then label = intent(step.target) or "" end
    return {name = name, icon = if step.image then "gallery" else iconOf(name), title = label, failed = failed(step),
        state = if step.requested then "requested" else nil,
        running = step.status == "running", ms = step.duration_ms, start = step.started_at_ms}
end

function M.presentation(row, tasks)
    local d = row.detail or {}
    local tool, info = d.tool or {}, calls(row)
    local name, args = nameOf(d.name or tool.name), input(row)
    local icon = iconOf(name)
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
    local label = title(name, args, running, error)
    if label == "" and #steps > 0 then
        local first = receipt(steps[1])
        label = if first.title ~= "" then first.title else first.name
        if count > 1 then label ..= " + " .. (count - 1) .. " more" end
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

-- Keep the icon, title and chevron in one keyboard and pointer target.
-- The spare space before the clocks belongs to transcript selection.
function M.header(id, item, toggle, open, extra, hasDetail)
    local function ink()
        local x = item:get()
        return if x.failed then "$danger" elseif x.running then "$accent" else "$text.secondary"
    end
    local function titleText()
        local x = item:get()
        if x.title ~= "" then return x.title end
        if x.name == "exec" or x.name == "bash" or x.name == "shell" then return "Command" end
        return (string.gsub(x.name, "^%l", string.upper))
    end
    local function label()
        local x = item:get()
        return (if open() then "Collapse " else "Show result · ") .. x.name
            .. (if x.title == "" then "" else " " .. x.title)
            .. (if x.state and x.state ~= "" then " · " .. x.state else "")
    end
    local function identity(expandable)
        local props = {id = "tool-result-" .. id, h = 26, min_w = 0, px = 0, py = 0,
            items = "center", gap = "$space.2",
            ui.row {id = "tool-icon-" .. id, shrink = 0,
                ds.Icon {name = function() return item:get().icon end, size = 15, color = ink}},
            ui.text {titleText, id = "tool-title-" .. id, literal = true, text_size = "$font.size.md",
                min_w = 0, truncate = true, color = if hasDetail then "$text.secondary" else "$text.primary"},
        }
        if not expandable then return ui.row(props) end
        props.rounded, props.bg, props.hover = "$radius.sm", "#00000000", {bg = "$hover"}
        props.cursor, props.label, props.expanded, props.on_click = "pointer", label, open, toggle
        table.insert(props, ui.row {id = "tool-chevron-" .. id, shrink = 0,
            ds.Icon {name = function() return if open() then "alt-arrow-down" else "alt-arrow-right" end,
                size = 12, color = "$text.secondary"}})
        return ui.button(props)
    end
    return ui.row {w_full = true, min_w = 0, items = "center", gap = "$space.2", shrink = 0,
        if hasDetail then ui.show(hasDetail, function() return identity(true) end, function() return identity(false) end)
            else identity(true),
        ui.div {grow = 1, min_w = 0, basis = 0},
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

local function mediaRow(image, pictures, media, header)
    return ui.show(function() return image() ~= nil end, function()
        return ui.row {w_full=true, min_w=0, items="center", gap="$space.2",
            if pictures and media then ui.presence(function()
                local entry, gallery = image(), media()
                return if entry and entry.index and gallery then gallery.key .. "/" .. entry.index else nil
            end, function()
                return require("@app/screens/chat/history_media").toolImage(media(), pictures, image().index)
            end) else nil,
            ui.text {function()
                local entry = image()
                if not entry then return "" end
                local prefix = if header and string.find(header(), entry.name, 1, true) then "" else entry.name .. " · "
                return prefix .. entry.description .. (if entry.note then " · " .. entry.note else "")
            end, literal=true, wrap=true, selectable=true, min_w=0, text_size="$font.size.sm", color="$text.secondary"},
        }
    end)
end

local function resultText(value, id)
    return ui.show(function() return value() ~= "" end, function()
        return ui.column {w_full=true, shrink=0, bg="$zeron.secondary.bg", rounded="$radius.md", p="$space.2",
            mono(value, "tool-text-" .. id)}
    end)
end

local function receipts(now, report, pictures, media)
    local id = now:peek().id
    local rows = ui.each(ui.computed(function()
        return report:get().calls
    end), function(_, index, item)
        local key = id .. "-call-" .. index
        local info = ui.computed(function() return receipt(item:get()) end)
        local open = ui.use_state(false)
        local detail = ui.computed(function()
            local x = item:get()
            if x.input then return Report.arguments(x.tool, x.input, true) end
            local field = x.subject or {}
            if field.key and field.value then
                return Report.arguments(x.tool, {[field.key]=field.value}, true)
            end
            return x.preview or ""
        end)
        local function output() return item:get().output or "" end
        local function diagnostic()
            local x = item:get()
            local msg = x.diagnostic
            return if msg and not string.find(output(), msg, 1, true)
                and not string.find(report:get().text, msg, 1, true) then msg else ""
        end
        local function hasDetail() return detail:get() ~= "" or output() ~= "" end
        return ui.column {w_full=true, shrink=0,
            M.header(key, info, function() open:toggle() end, function() return open:get() end, nil, hasDetail),
            ui.show(function() return diagnostic() ~= "" end, function() return text(diagnostic, "danger") end),
            ui.show(function() return item:get().image ~= nil or (open:get() and hasDetail()) end, function()
                return ui.column {w_full=true, min_w=0, shrink=0, pl="$space.5", gap="$space.1",
                    mediaRow(function() return item:get().image end, pictures, media, function() return info:get().title end),
                    ui.show(function() return open:get() and detail:get() ~= "" end, function()
                        return mono(function() return detail:get() end, "tool-input-" .. key)
                    end),
                    ui.show(open, function() return resultText(output, key) end),
                }
            end),
        }
    end, {w_full=true})
    return ui.show(function() return #report:get().calls > 0 end, function()
        return ui.column {w_full=true, min_w=0, shrink=0, pl="$space.5",
            ui.div {id="tool-guide-" .. id, absolute=true, left=7, top=0, bottom=0, w=1,
                bg="$border.strong", pointer_events="none"},
            rows,
        }
    end)
end

local function actions(id, original, link, source)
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
                action("Copy original","copy",original),
                ui.show(function() return link() ~= nil end,function()
                    return action("Copy result link","paperclip",function()
                        local ref = link()
                        if ref then ui.clipboard.write(ref.handle) end
                    end)
                end),
                ui.show(function() return source() ~= "" end,function()
                    return action("Copy source","file-code",function() ui.clipboard.write(source()) end)
                end),
            }
        end,
    })
end

function M.ownsImages(row, media)
    if not media or #media.entries == 0 or #(row.images or {}) ~= #media.entries then return false end
    local d = row.detail or {}
    local name = nameOf(d.name or (d.tool or {}).name)
    if name ~= "read" and name ~= "batch" then return false end
    return Report.display(row, name, nil, input(row), media).bound
end

function M.detail(c, now, turn, inline, pictures, media)
    local open = ui.use_state(inline == true)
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
        return if row.role ~= "tool" then row.text or "" else Report.body(row)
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
    local offset = ui.use_state(0)
    local args = ui.computed(function() return input(now:get()) end)
    local function source()
        local value = args:get()
        if type(value) ~= "table" then return "" end
        local src = value.code or value.script or value.source or value.js or value.command or value.cmd
        return if type(src) == "string" then src else ""
    end
    local fields = ui.computed(function()
        local d = now:get().detail or {}
        return Report.arguments(nameOf(d.name or (d.tool or {}).name), args:get(), inline)
    end)
    local function link()
        return if allowed() then now:get().result_ref else nil
    end
    local function copy() ui.clipboard.write(output(now:peek())) end
    local function copyOriginal()
        ui.clipboard.write((expanded() or {}).text or now:peek().text or "")
    end
    local function disclosure()
        return ui.show(function()
            return fields:get() ~= ""
        end, function()
            local function label() return if source() ~= "" then "Source" else "Arguments" end
            return ui.button {id="tool-arguments-" .. id, label=label, expanded=arguments,
                h=22, px="$space.1", gap="$space.1", items="center", cursor="pointer",
                bg="#00000000", hover={bg="$hover"}, rounded="$radius.sm", on_click=function() offset:set(0) arguments:toggle() end,
                ui.text {label, text_size="$font.size.xs", color="$text.secondary"},
                ds.Icon {name=function() return if arguments:get() then "alt-arrow-down" else "alt-arrow-right" end,
                    size=12, color="$text.secondary"},
            }
        end)
    end
    local function content()
        local report = ui.computed(function()
            local row = now:get()
            local d = row.detail or {}
            local name = nameOf(d.name or (d.tool or {}).name)
            return Report.display(row, name, (expanded() or {}).text, args:get(), if media then media() else nil)
        end)
        local function displayed()
            return report:get().text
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
            ui.show(arguments, function() return mono(function() return fields:get() end, "tool-input-" .. id) end),
            mediaRow(function() return report:get().image end, pictures, media),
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
            resultText(displayed, id),
            ui.show(function() return metadata() ~= "" end,function() return text(metadata, "tertiary") end),
        }
        if not inline then return ui.column {w_full=true, receipts(now, report), body} end
        -- Keep the controls reachable for long reports. A child list shares
        -- the bounded scroll with the output, directly below its parent.
        return ui.scroll {id="tool-output-" .. id, w_full=true, min_w=0, offset=offset, shrink=0,
            max_h=280, fade={8, 10}, fade_overflow=true,
            ui.column {w_full=true, min_w=0, shrink=0, gap="$space.1",
                receipts(now, report, pictures, media),
                ui.column {w_full=true, min_w=0, shrink=0, pl="$space.5", body},
            },
        }
    end
    return ui.column {w_full=true, min_w=0, gap="$space.1",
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
        if inline then content() else nil,
        ui.row {w_full=true, gap="$space.1", flex_wrap=true, items="center", shrink=0, pl=if inline then "$space.5" else nil,
            if inline then disclosure() else ui.show(tool,function()
                return c.button(function() return if open:get() then "Collapse" else "Show result" end,
                    function() open:toggle() arguments:set(false) stored:set(nil) end, "secondary")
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
                return c.button("Copy original",copyOriginal)
            end),
            if turn then ui.show(function() return now:get().turn_diff == true end, function()
                return c.button("Turn diff",turn)
            end) else nil,
            if inline then ui.div {grow=1, min_w=0} else nil,
            if inline then actions(id, copyOriginal, link, source) else nil,
        },
        if inline then nil else ui.show(function() return not tool() or open:get() end, function()
            if not tool() then return text(function() return output(now:get()) end, "primary") end
            return ui.column {w_full=true, min_w=0, shrink=0, gap="$space.1",
                content(),
                ui.show(function() return fields:get() ~= "" end, function()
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
