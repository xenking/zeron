-- Use the native text editor's atomic ranges. Positions are character offsets
-- inside ZGX, byte offsets at the selection boundary and on the wire.
local A = require("@ds/composer_atoms")
local Viewer = require("@app/screens/chat/media_preview")
local M = {}

local function bytes(text, pos) return A.byte_of_char(text, pos) end
local function idOf(a) return a.data and a.data.media end
local function keyOf(a, index)
    local key = idOf(a)
    if key and index[key] then return key end
    return nil
end

local function encoded(text, atoms, index, limit)
    local chunks, position = {}, 0
    for _, a in ipairs(atoms) do
        local key = keyOf(a, index)
        if not key then continue end
        local i, j = bytes(text, a.from), bytes(text, a.to)
        if i < position or j > limit or j <= i then continue end
        -- Do not claim ordinary words during a batched text/atom update.
        if text:sub(i + 1, j) ~= a.data.label then continue end
        table.insert(chunks, text:sub(position + 1, i))
        table.insert(chunks, key)
        position = j
    end
    table.insert(chunks, text:sub(position + 1, limit))
    return table.concat(chunks)
end

local function style(svg)
    return { svg = { code = svg, width = 5.1, height = 3.14, descent = 1.2 },
        padding = { 1, 1, 1 }, radius = 6, bg = "$zeron.chip.bg" }
end

function M.bind(value, atoms)
    local field = { value = value, atoms = atoms, items = {}, byKey = {}, cache = {} }
    local pending, hydration, restoredText, restoredAt

    function field.focus_caret()
        if restoredText == value:peek() then return restoredAt end
        restoredText, restoredAt = nil, nil
        return nil
    end

    function field.encode()
        local text = value:peek()
        if hydration then
            if text == hydration.text then return hydration.saved end
            hydration = nil
        end
        if not next(field.byKey) then return text end
        return encoded(text, atoms:peek(), field.byKey, #text)
    end

    function field.caret()
        local el = A.editor(atoms)
        if not el then return end
        local _, at = el:selection_bytes()
        local text = value:peek()
        if not at or at >= #text then return end
        if not next(field.byKey) then return at end
        return #encoded(text, atoms:peek(), field.byKey, at)
    end

    function field.selection()
        local text, marks = value:peek(), atoms:peek()
        local el = A.editor(atoms)
        local a, b
        if el then a, b = el:selection_bytes() end
        a, b = a or #text, b or a or #text
        local first = #encoded(text, marks, field.byKey, math.min(a,b))
        local last = #encoded(text, marks, field.byKey, math.max(a,b))
        pending = field.owner
        return { text = field.encode(), start = first, ["end"] = last }
    end

    local function load(item)
        if item.kind ~= "image" or not item.read or field.cache[item.key] then return end
        field.cache[item.key] = true
        local owner = field.owner
        item.read(true):after(function(r)
            if owner ~= field.owner or not r or not r.svg or not field.byKey[item.key] then return end
            field.cache[item.key] = r.svg
            local marks, updated = table.clone(atoms:peek()), false
            for i, a in ipairs(marks) do
                if idOf(a) == item.key then
                    local next = table.clone(a)
                    next.style = style(r.svg)
                    marks[i], updated = next, true
                end
            end
            if updated then atoms:set(marks) end
        end, function() end)
    end

    function field.restore(owner, saved, items, pattern, savedCaret)
        local same = owner == field.owner
        local old = if same then field.byKey else {}
        if not same then field.cache = {} pending = nil end
        field.items, field.byKey, field.owner = items, {}, owner
        for _, item in ipairs(items) do field.byKey[item.key] = item end
        if same and field.encode() == saved then return end
        local chunks, marks = {}, {}
        local position, chars, count, caret = 1, 0, 0, nil
        local restoreAt = savedCaret
        local function push(piece)
            table.insert(chunks, piece)
            chars += A.char_len(piece)
            count += #piece
        end
        for first, key, after in saved:gmatch(pattern or "()(%[#draft%-%x+%])()") do
            local item = field.byKey[key]
            if not item then continue end
            push(saved:sub(position, first-1))
            -- ZGX replaces one object character with one inline picture.
            local label = if item.kind == "image" then "\u{fffc}" else item.name
            label = label:gsub("[%c]", " ")
            if A.char_len(label) > 30 then label = label:sub(1,bytes(label,18)) .. "…" .. label:sub(bytes(label,A.char_len(label)-8)+1) end
            local data = { media = key, kind = item.kind, label = label, file_icon = item.name }
            local svg = field.cache[key]
            local from = chars
            push(label)
            table.insert(marks, { id = key .. "-" .. #marks, name = item.name,
                from = from, to = chars, data = data,
                style = if type(svg) == "string" then style(svg) else A.style_of(data) })
            if pending == owner and not old[key] then caret = count end
            if savedCaret and savedCaret >= first then
                restoreAt = count + math.max(0, savedCaret - (after - 1))
            end
            position = after
        end
        push(saved:sub(position))
        local text = table.concat(chunks)
        -- A mounted ZGX editor can publish the old draft's final on_atoms
        -- while its value is changing. Don't mistake this for a user edit.
        local update = { text = text, saved = saved }
        hydration = if #marks > 0 then update else nil
        pending = nil
        ui.batch(function()
            if same and caret then
                A.apply(value, atoms, text, marks, nil, caret)
            else
                if value:peek() ~= text then value:set(text) end
                atoms:set(marks)
            end
        end)
        if caret then
            local el = A.editor(atoms)
            if el then el:focus() el:set_selection_bytes(caret,caret) end
        end
        restoredText, restoredAt = nil, nil
        if restoreAt and not caret then
            restoredText, restoredAt = text, restoreAt
            -- Restore after binding. Never grab focus from the active control.
            ui.after(0, function()
                if field.owner == owner and value:peek() == text and restoreAt < #text then
                    local el = A.editor(atoms)
                    if el then el:set_selection_bytes(restoreAt, restoreAt) end
                end
            end)
        end
        if #marks == 0 then return end
        for _, item in ipairs(items) do load(item) end
        ui.after(0, function()
            if hydration ~= update then return end
            if value:peek() == text and (#A.live(atoms) ~= #marks or #atoms:peek() ~= #marks) then
                local clean = {}
                for i, a in ipairs(marks) do
                    local copy = table.clone(a)
                    local svg = field.cache[idOf(a)]
                    if type(svg) == "string" then copy.style = style(svg) end
                    clean[i] = copy
                end
                atoms:set(clean)
            end
            hydration = nil
        end)
    end

    function field.open(atom)
        local wanted = idOf(atom)
        if not wanted then return end
        local list, i = {}, nil
        for _, mark in ipairs(atoms:peek()) do
            local item = field.byKey[idOf(mark)]
            if not item then continue end
            table.insert(list, item)
            if mark.id == atom.id or (not i and item.key == wanted) then i = #list end
        end
        if i then Viewer.open(list, i) end
    end

    function field.remove(key)
        local el = A.editor(atoms)
        if not el then return end
        local text = value:peek()
        for _, a in ipairs(atoms:peek()) do
            if idOf(a) == key then
                el:focus()
                el:set_selection_bytes(bytes(text, a.from), bytes(text, a.to))
                el:replace_selection("")
                return
            end
        end
    end

    return field
end

return M
