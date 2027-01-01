-- Presentation only. Never infer an actionable handle from text, or rewrite
-- the byte string used for the report, clipboard, file diff or stored result.
local M = {}

local function decode(text)
    local ok, value = pcall(ui.json.decode, text)
    if ok and type(value) == "table" then return value end
    return nil
end

-- Current Jcode reports include the exact boundary, in UTF-8 bytes. A bad
-- boundary must leave the report intact, even if it ends in a plausible footer.
function M.body(row)
    local raw, detail = row.text or "", row.detail or {}
    local n = (detail.receipts or detail.tool or {}).report_body_bytes
    if type(n) == "number" and n >= 0 and n < #raw and n % 1 == 0 then
        local nextByte = string.byte(raw, n + 1)
        if nextByte < 128 or nextByte >= 192 then return string.sub(raw, 1, n) end
    end
    return raw
end

-- Old Code Mode transcripts sometimes only have the rendered receipt.
-- Recognize the complete final block, never a footer in an arbitrary log.
local function legacy(raw)
    local start, count, suffix = string.match(raw, "^.*()\n%[(%d+) tool calls?, %d+%.%d+s([^\n]*)%]\n?$")
    if not start or (suffix ~= "" and not string.match(suffix, "^, stored: ")) then return raw end
    local report = string.sub(raw, 1, start - 1)
    local at = string.match(report, "^.*()\ncalls:\n")
    if not at then return report end
    local calls = {}
    for line in string.gmatch(string.sub(report, at + 8), "[^\n]+") do
        local name, status, ms, note = string.match(line, "^ +#%d+ (%S+) (%S+) (%d+)ms %d+B(.*)$")
        if name then
            if #calls >= 40 then return raw end
            table.insert(calls, {tool = name, status = if status == "ok" then "success" else status,
                duration_ms = tonumber(ms), preview = string.match(note, "^ %- (.+)")})
        elseif not string.match(line, "^ +%.%.%.%d+ more %(") then return raw end
    end
    if #calls == 0 or #calls ~= math.min(40, tonumber(count)) then return raw end
    return string.sub(report, 1, at - 1), calls
end

local function preview(raw, ref)
    if not ref or not ref.bytes or not ref.handle then return raw end
    local first, rest = string.match(raw, "^([^\n]+)\n?(.*)$")
    local prefix = "Result stored (" .. ref.bytes .. " bytes)"
    if first == prefix .. ". Use read_result." then
        local descriptor = decode(rest)
        if descriptor and descriptor.handle == ref.handle then
            local head = if type(descriptor.preview) == "string" then descriptor.preview else ""
            return if type(descriptor.tail) == "string" then head .. "\n[…]\n" .. descriptor.tail else head
        end
    elseif first == prefix .. ": " .. ref.handle or first == prefix .. ": " .. ref.handle .. ". Use read_result." then
        return (string.gsub(rest, "^%d+ lines, %d+ bytes omitted%. read_result select=%b{}%.\n?", ""))
    end
    return raw
end

local function clean(text)
    text = string.gsub(text, "\27%[[0-9;?]*[A-Za-z]", "")
    text = string.gsub(text, "\r\n", "\n")
    text = string.gsub(text, "\t", "    ")
    local last = #text
    while last > 0 and string.byte(text, last) == 10 do last -= 1 end
    return string.sub(text, 1, last)
end

-- Only unwrap the server's stored-result transport. Leave ordinary JSON
-- intact for the viewer, including key order and numbers wider than a double.
local function encode(value)
    local ok, text = pcall(ui.json.encode, value)
    return if ok then text else nil
end

local function page(text, name, input)
    if name ~= "read_result" or not string.match(text, "^%s*{") or #text > 65536 then return text end
    local data = decode(text)
    if not data then return text end
    if data.encoding == "base64" and type(data.bytes) == "number" and type(data.offset) == "number" then
        return data.bytes .. " bytes at offset " .. data.offset .. " · Binary data available in the original"
    end
    if type(data.value) == "string" and not data.items then return data.value end
    if data.value ~= nil then return text end
    if type(data.hint) == "string" and not data.items then return data.hint end
    if type(data.items) == "table" then
        for key in pairs(data) do
            if key ~= "items" and key ~= "next_offset" then return text end
        end
        local kind = if type(input) == "table" and type(input.select) == "table" then input.select.kind else nil
        if #data.items == 0 and name == "read_result" then return "No matching items" end
        if kind == "json" then return text end
        local lines = {}
        for i, part in ipairs(data.items) do
            if type(part) == "string" then
                table.insert(lines, part)
                if i < #data.items and string.sub(part, -1) ~= "\n" then table.insert(lines, "\n") end
            elseif type(part) == "table" and type(part.line) == "number" and type(part.preview) == "string" then
                table.insert(lines, (part.line + 1) .. "  " .. part.preview .. "\n")
            else
                return text
            end
        end
        if #lines > 0 then return table.concat(lines) end
    end
    return text
end

local function language(name, field)
    if field == "command" or field == "cmd" or name == "bash" or name == "shell" then return "shell" end
    if name == "codemode" or name == "exec" or name == "desktop" or field == "js"
        or name == "node_repl" or string.match(name or "", "^node_repl%.") then return "javascript" end
    return nil
end

function M.arguments(name, args, inline, nestedInputs)
    if type(args) ~= "table" then
        local raw = if type(args) == "string" then args else ""
        return {text=raw, language=language(name)}
    end
    local fields, code, lang = {}, nil, nil
    for _, key in ipairs({"code", "script", "source", "js", "command", "cmd"}) do
        if type(args[key]) == "string" and args[key] ~= "" then
            code, lang = key, language(name, key)
            break
        end
    end
    for k, v in pairs(args) do
        if nestedInputs and k == "tool_calls" then continue end
        if name == "read_result" and k == "handle" then continue end
        if inline and k == "intent" then continue end
        if k ~= code then fields[k] = v end
    end
    local rest = if next(fields) then encode(fields) or "" else ""
    if not code then return {text=rest} end
    return {text=args[code], language=lang, options=rest, source=args[code]}
end

-- The Jcode batch renderer emits the original dispatch order followed by
-- exact totals. Validate the entire frame before matching even one section.
-- A tool can itself print a delimiter, so ambiguous output stays together.
local function batchSections(raw, steps)
    local finish, ok, errors = string.match(raw, "^.*()\n\nCompleted: (%d+) succeeded, (%d+) failed\n?$")
    if not finish or tonumber(ok) + tonumber(errors) ~= #steps then return nil end
    local positions, sections = {}, {}
    for pos, ordinal, name, from in string.gmatch(raw, "()%-%-%- %[(%d+)%] ([^\n]+) %-%-%-\n()") do
        if pos ~= 1 and string.sub(raw, pos - 2, pos - 1) ~= "\n\n" then continue end
        local i = #positions + 1
        if tonumber(ordinal) ~= i or not steps[i] or steps[i].tool ~= name then return nil end
        table.insert(positions, {start=pos, from=from})
    end
    if #positions ~= #steps or not positions[1] or positions[1].start ~= 1 then return nil end
    for i, pos in ipairs(positions) do
        local stop = if positions[i + 1] then positions[i + 1].start - 2 else finish
        if stop < pos.from then return nil end
        sections[i] = string.sub(raw, pos.from, stop - 1)
    end
    return sections
end

local function batchInput(args)
    if type(args) ~= "table" or type(args.tool_calls) ~= "table" or #args.tool_calls > 128 then return {} end
    local list = {}
    for i, req in ipairs(args.tool_calls) do
        if type(req) ~= "table" or type(req.tool or req.name) ~= "string" then return {} end
        local name = string.gsub(req.tool or req.name, "^functions%.", "")
        local fields = req.parameters or req.arguments or req.args or req.input
        if type(fields) ~= "table" then
            fields = table.clone(req)
            fields[if req.tool then "tool" else "name"] = nil
        end
        list[i] = {tool=name, intent=req.intent or fields.intent, input=fields}
    end
    return list
end

local function batch(info, args, body)
    local requested, recorded = batchInput(args), info.codemode_calls or {}
    local complete = (info.codemode_calls_omitted or 0) == 0
    local matched = complete and #requested == #recorded
    for i, call in ipairs(recorded) do
        if not requested[i] or requested[i].tool ~= call.tool then matched = false break end
    end
    local steps = if #recorded > 0 then recorded else requested
    local sections = if complete then batchSections(body, steps) else nil
    local result = {}
    for i, step in ipairs(steps) do
        local x = table.clone(step)
        if matched then
            x.input = requested[i].input
            x.intent = x.intent or requested[i].intent
        end
        if sections then x.output = sections[i] end
        x.requested = not sections and #recorded == 0
        result[i] = x
    end
    return result, (if sections then "" else body), #requested > 0 and (#recorded == 0 or matched)
end

-- read.rs labels successful vision results with the original path. The
-- filename can only position an already attached image. It is never opened.
local function imageInfo(body)
    local path, bytes, dimensions, note = string.match(body,
        "^Image: ([^\n]+) %(([%d%.]+ [A-Za-z]+)%)\nDimensions: ([^\n]+)\n([^\n]*)Image sent to model for vision analysis%.\n?$")
    if not path then return nil end
    local basename = string.match(path, "([^/\\]+)$")
    if not basename then return nil end
    return {name=basename, description=string.gsub(dimensions, "(%d)x(%d)", "%1 × %2") .. " · " .. bytes,
        note=if note ~= "" then note else nil}
end

local function wrapperBody(body, info, stored, nested)
    if (stored or info.report_body_bytes == nil) and (string.match(body, "^console:\n")
        or string.match(body, "^result:") or string.match(body, "^Result stored %(")) then
        local report, old = legacy(body)
        if #nested == 0 and old then nested = old end
        body = report
    end
    if string.match(body, "^console:\n") then
        body = string.sub(body, 10)
        body = string.gsub(body, "\n\n?result: undefined\n?$", "")
        body = string.gsub(body, "^(.*)\n\nresult:\n", "%1\n\n", 1)
    elseif string.match(body, "^result:\n") then
        body = string.sub(body, 9)
    elseif string.match(body, "^result: undefined\n?$") then body = ""
    elseif string.match(body, "^result: +[{%[]") then body = string.gsub(body, "^result: +", "") end
    return body, nested
end

function M.display(row, name, stored, args, media)
    local detail = row.detail or {}
    local info = detail.receipts or detail.tool or {}
    local body, nested = stored or M.body(row), info.codemode_calls or {}
    local nestedInputs = false
    if not stored then body = preview(body, row.result_ref) end
    if name == "batch" then
        nested, body, nestedInputs = batch(info, args, body)
    elseif name == "codemode" or name == "exec" or name == "desktop" then
        body, nested = wrapperBody(body, info, stored, nested)
        -- The descriptor can also appear inside console output.
        if not stored then body = preview(body, row.result_ref) end
    end
    local images, steps = {}, {}
    for i, original in ipairs(nested) do
        local step = table.clone(original)
        local text = step.output or ""
        if step.tool == "codemode" or step.tool == "exec" or step.tool == "desktop" then
            text = wrapperBody(text, step, false, {})
        end
        if step.tool == "read" then step.image = imageInfo(text) end
        if step.image then
            table.insert(images, step.image)
            step.output = nil
        elseif step.output then
            step.output = clean(page(text, step.tool, step.input))
        end
        steps[i] = step
    end
    local image = if name == "read" then imageInfo(body) else nil
    if image then
        table.insert(images, image)
        body = ""
    end
    -- Only take ownership of a complete, matching gallery. Mixing files
    -- and images or losing a frame must leave the original gallery intact.
    local entries = if media then media.entries else {}
    local bound = #images > 0 and #images == #entries and #images == #(row.images or {})
    if bound then
        for i, entry in ipairs(entries) do
            if not entry.tool or entry.marker ~= "image" or entry.src ~= row.images[i].src
                or entry.name ~= images[i].name then
                bound = false
                break
            end
        end
    end
    if bound then
        for i, entry in ipairs(images) do entry.index = i end
    end
    return {text=clean(page(body, name, args)), name=name, calls=steps, nestedInputs=nestedInputs, image=image, bound=bound}
end

return M
