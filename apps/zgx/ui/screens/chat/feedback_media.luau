-- The caller owns one encoded draft. The editor sees only text, badges and
-- thumbnails. Never infer an attachment from a file name, path or other field.
local ds = require("@ds")
local Inline = require("@app/screens/chat/inline_media")
local Atoms = require("@ds/composer_atoms")
local state = ui.shared("astra", {})
local M = {}

function M.ask(d, i, slot, label, bind)
    if not d.can_attach or (bind and not d.reply_files) then return nil end
    return { scope = "ask", stamp = d.stamp, source = d.source, question = i,
        label = label, field = bind, button = "ask-attach-" .. i .. "-" .. slot,
        pictures = not d.reply_files }
end

local function key(id) return "[#draft-" .. id:gsub("%-", "") .. "]" end

function M.summary(text, files)
    if not text or not text:find("[#draft-",1,true) then return text end
    local names = {}
    for _, item in ipairs(files or {}) do names[key(item.id)] = item.name end
    return (text:gsub("%[#draft%-%x+%]", function(k) return "[" .. (names[k] or "Attachment") .. "]" end))
end

local function files(s, target)
    if target.scope == "ask" then
        for _, d in ipairs(s.j and s.j.decisions or {}) do
            if d.source == target.source and d.stamp == target.stamp and not d.blocked then
                return d.images or {}
            end
        end
        return nil
    end
    return s.reply_files or {}
end

local function matches(f, t)
    if t.scope == "ask" then
        return f.inline and f.question == t.question and f.label == t.label and f.field == t.field
    end
    return f.scope == t.scope and f.key == t.key
end

-- Only an explicit cancel or an acknowledged turn ends a field's lifetime.
-- Hiding its panel or switching to a preview must keep its snapshots.
function M.discard(token, scope, id)
    local s = state:peek()
    if token ~= s.token then return end
    for _, file in ipairs(s.reply_files or {}) do
        if file.scope == scope and file.key == id then
            ui.invoke("astra", {token=token, op="reply_file", arg={scope=scope,key=id,discard=true}})
            return
        end
    end
end

function M.prepare(props, target, multiline, disabled)
    if not target then return end
    local owner = state:peek().token
    local raw, value, atoms = props.value, ui.use_state(""), ui.use_state({})
    props.input_ref = props.input_ref or ui.ref()
    Atoms.bind_editor(atoms, props.input_ref)
    props.value, props.dictation = value, false
    props.rows = if multiline then props.rows or 2 else 1
    props.max_rows = props.max_rows or 6
    local field = Inline.bind(value, atoms)
    local selection, dead
    ui.on_cleanup(function() dead = true end)
    local function allowed()
        local s = state:get()
        if dead or s.token ~= owner or not files(s,target) then return false end
        if s.recording or s.rig_voice and s.rig_voice.clip or s.j and (s.j.transcribing or s.j.transcript) then return false end
        return disabled ~= true and (type(disabled) ~= "function" or not disabled())
    end
    local function add(paths, image, at)
        if not allowed() then return end
        local arg = table.clone(target)
        arg.inline, arg.paths, arg.image = true, paths, image
        if target.scope == "ask" then arg.kind = "answer_image" end
        selection = at or field.selection()
        local retired = {}
        for _, f in ipairs(files(state:peek(),target) or {}) do
            if matches(f,target) and not raw:peek():find(key(f.id),1,true) then
                table.insert(retired, f.id)
            end
        end
        if #retired > 0 then arg.retired = retired end
        ui.invoke("astra", { token = owner, op = if arg.kind then "decision" else "reply_file", arg = arg })
    end
    local function drop(items)
        local paths = {}
        for _, item in ipairs(items) do
            if item.path then table.insert(paths,item.path) end
        end
        if #paths > 0 then add(paths) end
        return #paths > 0
    end
    local function paste(e)
        if e.files and #e.files > 0 then return drop(e.files) end
        if e.text ~= nil or not allowed() then return false end
        local at = field.selection()
        ui.clipboard.read_image():after(function(image)
            if image and allowed() then add(nil, image, at) end
        end)
        return true
    end

    local function item(f)
        local mark = key(f.id)
        return {
            key = mark, name = f.name, token = owner,
            kind = if (f.mime or ""):sub(1,6) == "image/" then "image" else "file",
            read = function(thumb)
                return ui.call("astra.feedback_media", {token = owner, id = f.id, target = target, thumbnail = thumb})
            end,
            valid = function(s)
                if s.token ~= owner then return false end
                for _, file in ipairs(files(s,target) or {}) do
                    if file.id == f.id and matches(file,target) then return true end
                end
                return false
            end,
            remove = function()
                if allowed() then field.remove(mark) end
            end,
        }
    end
    local last, signature
    ui.effect(function()
        local s, saved = state:get(), raw:get()
        if dead or s.token ~= owner then return end
        local list = files(s,target)
        if not list then return end
        local ids, items, added = {}, {}, {}
        for _, file in ipairs(list) do
            if matches(file,target) then
                local mark = key(file.id)
                table.insert(ids, mark)
                table.insert(items, item(file))
                if selection and not field.byKey[mark] then table.insert(added, mark) end
            end
        end
        local nextSignature = table.concat(ids)
        if last == saved and signature == nextSignature then return end
        signature = nextSignature
        if #added > 0 then
            local at = selection
            if at.text ~= saved then at = field.selection() end
            selection = nil
            saved = saved:sub(1, at.start) .. table.concat(added, " ") .. saved:sub(at["end"] + 1)
            raw:set(saved)
        end
        last = saved
        field.restore(owner, saved, items)
    end)
    ui.effect(function()
        value:get()
        atoms:get()
        if dead or last == nil or state:peek().token ~= owner or last ~= raw:peek() then return end
        local saved = field.encode()
        if saved ~= last then last = saved raw:set(saved) end
    end)
    -- The editor measures a bare label or one object character. Include
    -- the badge icon, inset, and the thumbnail width in the wrap probe.
    local function measure(text)
        local chunks, pos = {}, 0
        for _, a in ipairs(atoms:get()) do
            local i, j = Atoms.byte_of_char(text,a.from), Atoms.byte_of_char(text,a.to)
            if i < pos or not a.data or text:sub(i+1,j) ~= a.data.label then continue end
            table.insert(chunks,text:sub(pos+1,i))
            local blank = "\u{2003}\u{2060}"
            if a.data.kind == "image" then
                table.insert(chunks, blank:rep(5) .. "\u{2002}")
            else
                table.insert(chunks, blank:rep(3) .. a.data.label:gsub(" ", "\u{a0}"))
            end
            pos = j
        end
        table.insert(chunks,text:sub(pos+1))
        return table.concat(chunks)
    end
    props.media = {
        measure = measure,
        atoms = atoms, paste = paste, drop = drop,
        open = function(a) if a then field.open(a) end return true end,
        button = ds.IconButton {
            id = target.button, icon = "plus", label = if target.pictures then "Add image" else "Attach files",
            focus_on_press = false, w = 20, h = 20, size = "sm", tone = "quiet",
            disabled = function() return not allowed() end, on_click = function() add(nil) end,
        },
    }
end

return M
