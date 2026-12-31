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
    if not ref then return raw end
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

local function lines(text)
    -- read_result returns physical lines, including their original endings.
    if #text > 65536 or not string.match(text, "^%s*{") then return text end
    local page = decode(text)
    if not page or type(page.items) ~= "table" or #page.items == 0 then return text end
    for k in pairs(page) do
        if k ~= "items" and k ~= "next_offset" then return text end
    end
    for i, part in ipairs(page.items) do
        if type(part) ~= "string" or (i < #page.items and string.sub(part, -1) ~= "\n") then return text end
    end
    return table.concat(page.items)
end

function M.display(row, name, stored)
    local detail = row.detail or {}
    local info = detail.receipts or detail.tool or {}
    local body = stored or M.body(row)
    local nested = info.codemode_calls or {}
    local wrapper = name == "codemode" or name == "exec" or name == "desktop"
    if wrapper then
        if (stored or info.report_body_bytes == nil) and (string.match(body, "^console:\n")
            or string.match(body, "^result:") or string.match(body, "^Result stored %(")) then
            local report, old = legacy(body)
            if #nested == 0 and old then nested = old end
            body = report
        end
        if string.match(body, "^console:\n") then
            body = string.sub(body, 10)
            body = string.gsub(body, "\n\n?result: undefined\n?$", "")
            body = string.gsub(body, "\n\nresult:\n", "\n\n", 1)
        elseif string.match(body, "^result:\n") then
            body = string.sub(body, 9)
        elseif string.match(body, "^result: undefined\n?$") then body = "" end
        if not stored then body = preview(body, row.result_ref) end
    end
    if name == "read_result" or wrapper then body = lines(body) end
    body = string.gsub(body, "\27%[[0-9;?]*[A-Za-z]", "")
    body = string.gsub(body, "\r\n", "\n")
    body = string.gsub(body, "\t", "    ")
    body = string.gsub(body, "\n+$", "")
    return {text = body, calls = nested}
end

return M
