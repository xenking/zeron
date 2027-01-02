-- The transcript and Results panel share one read-only view. All layout
-- changes stay here. Copy, stored-result offsets and diffs use the originals.
local ds = require("@ds")
local Syntax = require("@ds/syntax")
local M = {}
local MAX_BYTES, MAX_SPANS = 65536, 4096

local function json(text)
    if #text > MAX_BYTES or not string.match(text, "^%s*[{%[]") then return nil end
    local valid, value = pcall(ui.json.decode, text)
    if valid and type(value) == "table" then return value end
    return nil
end

-- On validated JSON, insert whitespace only between the design system's
-- tokens. Decoding and re-encoding here would reorder keys and round long IDs.
local function indent(lines, emit)
    local depth, pending = 0, false
    local function token(t, color, structural)
        local mark = structural and t
        local opener = mark == "{" or mark == "["
        local closer = mark == "}" or mark == "]"
        if closer then depth -= 1 end
        -- An opening bracket immediately followed by its closer stays compact.
        if closer ~= pending then emit("\n" .. string.rep("  ", depth)) end
        if opener then depth += 1 end
        pending = opener or mark == ","
        emit(if mark == ":" then ": " else t, color)
    end
    for _, line in ipairs(lines) do
        for _, run in ipairs(line) do
            local t = run.text
            if run.color == "$zeron.syntax.punctuation" or run.color == "$zeron.syntax.operator" then
                for c in string.gmatch(t, ".") do token(c, run.color, true) end
            elseif run.color ~= "$zeron.syntax.text" or not string.match(t, "^%s+$") then
                token(t, run.color, false)
            end
        end
    end
end

-- For long single-line sources, wrap at real command/statement boundaries.
-- Quoted strings and $(...) are their own runs, never split on their contents.
local function script(text, lang, emit)
    local lines = Syntax.lines(text, lang)
    -- Multiline constructs and loop headers need their original boundaries.
    local canWrap = not string.find(text, "\n", 1, true)
        and not string.find(text, "`", 1, true)
        and not (lang == "shell" and string.find(text, "<<", 1, true))
        and not (lang == "javascript" and (string.find(text, "for%s*%(") or string.find(text, "//", 1, true)))
    for i, line in ipairs(lines) do
        if i > 1 then emit("\n") end
        local width = 0
        for _, run in ipairs(line) do width += #run.text end
        local wrap = width > 88 and canWrap
        local split = false
        for j, run in ipairs(line) do
            local t = if split then string.gsub(run.text, "^ +", "") else run.text
            emit(t, run.color)
            local prev = line[j - 1]
            split = wrap and j < #line and not (prev and string.sub(prev.text, -1) == "\\") and (
                (lang == "shell" and run.color == "$zeron.syntax.operator" and (t == ";" or t == "&&" or t == "||"))
                or (lang == "javascript" and run.color == "$zeron.syntax.punctuation" and string.sub(t, -1) == ";"))
            if split then emit("\n") end
        end
    end
    if string.sub(text, -1) == "\n" then emit("\n") end
end

local function spans(text, lang)
    local parts, colors, bytes = {}, {}, 0
    local function emit(t, color)
        bytes += #t
        if t == "" or bytes > 3 * MAX_BYTES then return end
        table.insert(parts, t)
        if #parts <= MAX_SPANS then colors[#parts] = color end
    end
    if lang then
        script(text, lang, emit)
    elseif json(text) then
        indent(Syntax.lines(text, "json"), emit)
    elseif string.find(text, "\n\n", 1, true) or string.match(text, "^[%a ]+:\n%s*[{%[]") then
        -- Jcode's todo output has a JSON array, optional labelled JSON
        -- sections (Plan, Goals, updates) and free-form continuations.
        for i, section in ipairs(string.split(text, "\n\n")) do
            if i > 1 then emit("\n\n") end
            local label, body = string.match(section, "^([%a ]+:\n)(.*)$")
            if json(body or section) then
                if label then emit(label) end
                indent(Syntax.lines(body or section, "json"), emit)
            else
                emit(section)
            end
        end
    end
    if bytes > 3 * MAX_BYTES or #parts == 0 then return nil end
    return parts, colors
end

function M.block(value, id, language)
    return ui.presence(function()
        local text = value()
        local lang = language and language()
        if #text > MAX_BYTES or not (lang or string.match(text, "^%s*[{%[]") or string.match(text, "^[%a ]+:\n%s*[{%[]")
            or string.find(text, "\n\n[ \t]*[{%[]") or string.find(text, "\n\n[%a ]+:\n%s*[{%[]")) then return "plain" end
        return (lang or "json") .. "\n" .. text
    end, function(key)
        local props = {id=id, shrink=0, literal=true, font="$font.mono", text_size="$font.size.sm",
            line_height="$font.line.md", color="$text.primary", w_full=true, min_w=0, wrap=true, selectable=true}
        if key ~= "plain" then
            local parts, colors = spans(value(), language and language())
            if parts then
                -- Dense reports still get indentation, without thousands of UI spans.
                if #parts > MAX_SPANS then
                    props[1] = table.concat(parts)
                    return ui.text(props)
                end
                for i, part in ipairs(parts) do
                    table.insert(props, ui.span {part, color=colors[i], literal=true})
                end
                return ui.rich(props)
            end
        end
        props[1] = value
        return ui.text(props)
    end, {w_full=true, min_w=0, shrink=0})
end

function M.input(fields, id)
    local function options() return fields:get().options or "" end
    return ui.column {w_full=true, min_w=0, shrink=0, gap="$space.1",
        M.block(function() return fields:get().text end, "tool-input-" .. id, function() return fields:get().language end),
        ui.show(function() return options() ~= "" end, function()
            return M.block(options, "tool-options-" .. id)
        end),
    }
end

local function todos(text)
    if #text > MAX_BYTES then return nil end
    local at = string.find(text, "\n\n", 1, true)
    local items = json(if at then string.sub(text, 1, at - 1) else text)
    if not items or #items == 0 or #items > 128 then return nil end
    local done = 0
    for _, task in ipairs(items) do
        if type(task) ~= "table" or type(task.content or task.name) ~= "string"
            or type(task.status) ~= "string" or #task.status > 40 then return nil end
        if task.status == "completed" then done += 1 end
    end
    local extra = if at then string.sub(text, at + 2) else ""
    return {items=items, extra=extra, label=done .. " of " .. #items .. " completed"}
end

local function checklist(tasks, showJson, id)
    local function toggleLabel() return if showJson:get() then "List" else "JSON" end
    return ui.column {w_full=true, min_w=0, shrink=0, gap="$space.1",
        ui.row {w_full=true, items="center", gap="$space.2",
            ui.text {function() return (tasks:get() or {}).label or "" end, grow=1,
                text_size="$font.size.xs", color="$text.secondary"},
            ui.button {id="tool-json-" .. id, label=toggleLabel, expanded=showJson, h=22,
                px="$space.2", cursor="pointer", bg="#00000000", hover={bg="$hover"}, rounded="$radius.sm",
                on_click=function() showJson:toggle() end,
                ui.text {toggleLabel, text_size="$font.size.xs", color="$text.secondary"}},
        },
        ui.show(function() return not showJson:get() end, function()
            return ui.each(ui.computed(function() return (tasks:get() or {}).items or {} end), function(_, _, item)
                local function status() return item:get().status end
                return ui.row {w_full=true, min_w=0, items="center", gap="$space.2", py="$space.1",
                    ds.Icon {name=function() return if status() == "completed" then "check-circle"
                        elseif status() == "cancelled" then "close-circle" else "clock-circle" end,
                        size=14, color=function() return if status() == "completed" then "$success"
                            elseif status() == "in_progress" then "$accent" else "$text.secondary" end},
                    ui.text {function() return item:get().content or item:get().name end,
                        text_size="$font.size.sm", min_w=0, grow=1, wrap=true, literal=true, selectable=true},
                    ui.show(function() return status() ~= "completed" end, function()
                        return ui.text {function() return (string.gsub(status(), "_", " ")) end,
                            text_size="$font.size.xs", color="$text.secondary", shrink=0, literal=true}
                    end),
                }
            end, {w_full=true})
        end),
    }
end

-- Keep additional sections discoverable without dumping plan metadata into the list.
local function additionalDetails(tasks, showJson, id)
    local function extra() return (tasks:get() or {}).extra or "" end
    return ui.show(function() return not showJson:get() and extra() ~= "" end, function()
        local open = ui.use_state(false)
        return ui.column {w_full=true, min_w=0, shrink=0,
            ui.button {id="tool-notes-" .. id, expanded=open, label="Additional details",
                h=22, items="center", gap="$space.1", bg="#00000000", cursor="pointer",
                on_click=function() open:toggle() end,
                ui.text {"Additional details", text_size="$font.size.xs", color="$text.secondary"},
                ds.Icon {name=function() return if open:get() then "alt-arrow-down" else "alt-arrow-right" end,
                    size=12, color="$text.secondary"}},
            ui.show(open, function() return M.block(extra, "tool-extra-" .. id) end),
        }
    end)
end

function M.output(value, id, name)
    return ui.show(function() return value() ~= "" end, function()
        local tasks = ui.computed(function() return if name() == "todo" then todos(value()) else nil end)
        local showJson = ui.use_state(false)
        return ui.column {w_full=true, min_w=0, shrink=0, bg="$zeron.secondary.bg", rounded="$radius.md", p="$space.2",
            ui.show(function() return tasks:get() ~= nil end, function() return checklist(tasks, showJson, id) end),
            additionalDetails(tasks, showJson, id),
            ui.show(function() return not tasks:get() or showJson:get() end, function()
                return M.block(value, "tool-text-" .. id)
            end),
        }
    end)
end

return M
