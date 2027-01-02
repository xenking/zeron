-- Jcode questions use the composer's deck. Unlike an access approval, picking
-- a row edits a local answer. Only Submit (or its keyboard equivalent) sends.
local ds = require("@ds")
local Details = require("@app/screens/chat/ask_details")
local Resize = require("@ds/resize_edge")
local Voice = require("@app/screens/chat/feedback_voice")
local Media = require("@app/screens/chat/feedback_media")
local Form = require("@app/screens/chat/ask_form")

local function trimmed(text)
    return string.match(text or "", "^%s*(.-)%s*$")
end

local function wording(q)
    local header = trimmed(q.header)
    local text = q.question
    if header ~= "" and string.sub(text, 1, #header) == header then
        return string.match(string.sub(text, #header + 1), "^%s*:%s*(%S.*)$") or text
    end
    return text
end

local function recommended(option)
    return string.match(option.label, "%(Recommended%)%s*$") ~= nil
end

local function focus(ref)
    local el = ref:peek()
    if el then el:focus() end
end

-- The selected labels and comment strings are local to this question's
-- revision. They survive tab changes but do not enter the main editor.
local function answerState(p, i, q)
    local input = p.inputs
    local private = Voice.sensitive(q.question .. " " .. (q.header or ""))
    local selected = p.inputState(input, "selected-" .. i, {}, "s" .. i, q.options, "selected")
    local other = p.inputState(input, "other-" .. i, "", if private then nil else "o" .. i)
    local a = { own = other, ownRef = ui.ref(), comments = {}, sensitive = private }

    function a.checked(k)
        return table.find(selected:get(), q.options[k].label) ~= nil
    end
    function a.pick(k, toggle)
        local nextList = if q.multi_select then table.clone(selected:peek()) else {}
        local label = q.options[k].label
        local index = table.find(nextList, label)
        if not index then table.insert(nextList, label) elseif toggle then table.remove(nextList, index) end
        selected:set(nextList)
        if not q.multi_select then other:set("") end
    end
    ui.effect(function()
        if not q.multi_select and trimmed(other:get()) ~= "" and #selected:peek() > 0 then
            selected:set({})
        end
    end)
    for k, option in ipairs(q.options) do
        if not a.landing and recommended(option) then a.landing = k end
        local key = i .. "-" .. option.label
        local sensitive = private or Voice.sensitive(option.label .. " " .. (option.description or ""))
        local slot = if sensitive then nil else "n" .. i .. "-" .. k
        local text = p.inputState(input, "comment-" .. key, "", slot)
        a.comments[k] = { text = text, ref = ui.ref(), sensitive = sensitive, open = p.inputState(input, "open-" .. key, trimmed(text:peek()) ~= "") }
        local before = text:peek()
        ui.effect(function()
            local value = text:get()
            if before ~= value and trimmed(value) ~= "" then a.pick(k, false) end
            before = value
        end)
    end
    function a.attached(label)
        if not label then
            if q.allow_other and not q.multi_select and #selected:peek() > 0 then selected:set({}) end
            return
        end
        for k, option in ipairs(q.options) do
            if option.label == label then a.pick(k, false) break end
        end
    end
    function a.includes(image)
        if image.label then return table.find(selected:get(), image.label) ~= nil end
        return q.allow_other and (q.multi_select or #selected:get() == 0)
    end
    function a.hasOtherImage()
        for _, image in ipairs(p.now:get().images or {}) do
            if not image.inline and image.question == i and not image.label and a.includes(image) then return true end
        end
        return false
    end
    function a.filled()
        return #selected:get() > 0 or trimmed(other:get()) ~= "" or a.hasOtherImage()
    end
    function a.response()
        local labels, notes = {}, {}
        for k, option in ipairs(q.options) do
            if a.checked(k) then
                table.insert(labels, option.label)
                local text = trimmed(a.comments[k].text:get())
                if text ~= "" then notes[option.label] = text end
            end
        end
        local free = trimmed(other:get())
        return { selected = if #labels > 0 then labels else nil, comments = if next(notes) then notes else nil,
            other = if free ~= "" and (#labels == 0 or q.multi_select) then free else nil }
    end
    return a
end

local function mark(multi, checked)
    return ui.div {
        w = 15, h = 15, shrink = 0, rounded = if multi then "$radius.sm" else "$radius.full",
        items = "center", justify = "center", border = 1,
        border_color = function() return if checked() then "$accent" else "$border.strong" end,
        bg = function() return if checked() and multi then "$accent" else "#00000000" end,
        color = "$accent.text",
        ui.show(checked, function()
            if multi then return ds.Icon { name = "check", size = 12 } end
            return ui.div { w = 7, h = 7, rounded = "$radius.full", bg = "$accent" }
        end),
    }
end

local ceiling = ui.state("jcode.ask.height", 0)
local function windowHeight()
    return (ui.window.size:get() or {}).height or 720
end

return ui.component(function(p)
    local c, d = p.c, p.d
    local owner = c.state:peek().token
    local questions = d.questions
    local count = #questions
    local last = if count > 1 then count + 1 else 1
    local answers = {}
    for i, q in ipairs(questions) do
        answers[i] = answerState(p, i, q)
        answers[i].rich = Details.rich(q)
    end
    -- A cancelled picker leaves the answer alone. A restored image is already
    -- bound to its draft and must not undo a later manual selection.
    local seen = {}
    for _, image in ipairs(d.images or {}) do seen[image.id] = true end
    ui.effect(function()
        local current = p.now:get()
        if current.stamp ~= d.stamp or current.source ~= d.source then return end
        for _, image in ipairs(current.images or {}) do
            local answer = answers[image.question]
            if answer and not seen[image.id] then
                seen[image.id] = true
                answer.attached(image.label)
            end
        end
    end)
    local tab = p.inputState(p.inputs, "page", 1, "p")
    if p.tasks then
        ui.effect(function()
            local a = answers[tab:get()]
            Details.expanded:set(a ~= nil and a.rich)
        end)
        ui.on_cleanup(function() Details.expanded:set(false) end)
    end
    local function landing(i)
        local a, q = answers[i], questions[i]
        if not q then return count + 1 end
        for k = 1, #q.options do
            if a.checked(k) then return k end
        end
        if q.allow_other and a.filled() then return #q.options + 1 end
        return a.landing or 1
    end
    local cursor = ui.use_state(landing(tab:peek()))
    local rows, frame, body, footer = {}, ui.ref(), ui.ref(), ui.ref()
    local edge = Resize.new {
        id = "ask-resize", label = "Resize question", min = 94, value = ceiling,
        initial = function() return windowHeight() * 0.37 end,
        max = function() return math.max(94, windowHeight() * 0.6 - 92 - math.max(0,(footer.height or 0)-34)) end,
        content = function() return body.height or 0 end,
    }
    local cap = edge.limit
    local offset, focused = ui.use_state(0), ui.use_state(false)
    local sent = ui.use_state(false)
    local form, collect
    if #d.fields > 0 or d.layout then
        if p.inputs then p.inputs.form = p.inputs.form or {} end
        form, collect = Form(c, d, p.inputs and p.inputs.form, p.first and count == 0, p.inputState)
    end

    local function live()
        local state = c.state:get()
        if state.token ~= owner or not require("@app/screens/shell/view").inline_answer() and c.panel:get() ~= "Decision" or state.managed
            or not state.j.online or state.j.read_only then return false end
        local current = p.now:get()
        return current.stamp == d.stamp and current.source == d.source and not current.blocked
    end
    local function waiting() return sent:get() or p.pending() end
    local read = Details.reader(c, d, live)
    local submittedOn
    ui.effect(function()
        local s = c.state:get()
        if submittedOn and submittedOn ~= s and (p.now:get().issue or s.j.error or (s.notice or "") ~= "") then
            submittedOn = nil
            sent:set(false)
        end
    end)
    local function submit(decline)
        if not live() or waiting() then return end
        local response = {}
        if decline then
            response.decline = true
        else
            if collect then
                local fields, invalid = collect()
                if invalid then return end
                response.fields = fields
            end
            if count > 0 then
                response.answers = {}
                for i,a in ipairs(answers) do response.answers[i] = a.response() end
            end
        end
        submittedOn = c.state:peek()
        sent:set(true)
        p.submit(response)
    end
    local function showRow(i, k)
        return focused:get() and tab:get() == i and cursor:get() == k
    end
    local function rowCount(i)
        local q = questions[i]
        return if q then #q.options + (if q.allow_other then 1 else 0) else count + 1
    end
    local function reveal(row)
        local ref = rows[row]
        if ref and ref:peek() then ref:peek():scroll_into_view { block = "nearest", animate = false } end
    end
    local function go(i, k)
        if i < 1 or i > last or waiting() or not live() then return end
        cursor:set(k or landing(i))
        local change = tab:peek() ~= i
        if change then
            rows = {}
            offset:set(0)
            tab:set(i)
        end
        focus(frame)
        if change then ui.after(0, function() if live() then reveal(cursor:peek()) end end)
        else reveal(cursor:peek()) end
    end
    local function advance()
        local i = tab:peek()
        if i < last then go(i + 1) else submit(false) end
    end
    local function release()
        if p.tasks then c.panel:set("") else c.show("") end
    end
    local function switch(e, by)
        if tab:peek() == last and by == 1 and e.key == "Tab" then release() else go(tab:peek() + by) end
    end
    local function inputKey(e, answer)
        if e.cmd or e.ctrl or e.alt then return false end
        if e.key == "Escape" or (e.shift and e.key == "Tab") then focus(frame)
        elseif e.key == "Tab" then switch(e, 1)
        elseif e.key == "Enter" and not e.shift then
            if answer and (trimmed(answer.own:peek()) ~= "" or answer.hasOtherImage()) then advance() end
        else return false end
        return true
    end
    local function edit(i, k)
        if waiting() then return end
        cursor:set(k)
        local a = answers[i]
        local entry = a.comments[k]
        if entry then
            if entry.open:peek() then focus(entry.ref)
            else
                entry.editing = true
                entry.open:set(true)
            end
        else focus(a.ownRef) end
    end
    local function key(e)
        -- Editor events bubble through the card. Leave text and caret keys to
        -- the field, including Space, N and the numbered option shortcuts.
        if e.editing or not focused:peek() or not live() or e.cmd or e.ctrl then return false end
        local name = e.key
        if e.alt then
            if p.move and #c.j().decisions>1 and (name=="ArrowLeft" or name=="ArrowRight") then
                p.move(if name=="ArrowLeft" then -1 else 1)
                return true
            end
            return false
        end
        if name == "Escape" then release() return true end
        if count == 0 or waiting() then return false end
        if name == "Tab" then switch(e, if e.shift then -1 else 1) return true end
        if e.shift then return false end
        local i, k = tab:peek(), cursor:peek()
        local a, q = answers[i], questions[i]
        if name == "ArrowLeft" then switch(e, -1)
        elseif name == "ArrowRight" then switch(e, 1)
        elseif name == "ArrowUp" or name == "ArrowDown" then
            local step = if name == "ArrowUp" then -1 else 1
            if k + step < 1 then go(i - 1, rowCount(i - 1))
            elseif k + step > rowCount(i) then go(i + 1, 1)
            else go(i, k + step) end
        elseif name == "Enter" then
            if not q then
                if k <= count then go(k) else advance() end
            elseif k > #q.options then edit(i, k)
            else
                if not a.filled() or (not q.multi_select and not a.rich) then a.pick(k, false) end
                advance()
            end
        elseif q and name == "n" and q.options[k] then edit(i, k)
        elseif q and name == " " and (q.multi_select or a.rich) and q.options[k] then a.pick(k, true)
        elseif q and string.match(name, "^[1-9]$") and q.options[tonumber(name)] then
            local n = tonumber(name)
            go(i, n)
            a.pick(n, true)
        else return false end
        return true
    end
    local function images()
        local visible = ui.computed(function()
            local list = {}
            for _, image in ipairs(p.now:get().images or {}) do
                local answer = answers[image.question]
                if not image.inline and answer and (tab:get() <= count or answer.includes(image)) then table.insert(list, image) end
            end
            return list
        end)
        return ui.each(visible, function(image)
            return ui.row { w_full = true, gap = "$space.1", items = "center",
                ds.Icon { name = "gallery", size = 14 },
                ds.Text { image.name, style = "caption", truncate = true, grow = 1, min_w = 0 },
                ui.show(function() return not answers[image.question].includes(image) end, function()
                    return ds.Text { "Not included", tone = "secondary", style = "caption" }
                end),
                ds.Text { "Q" .. image.question .. " · " .. (image.label or "Other"),
                    tone = "secondary", style = "caption", truncate = true, min_w = 0 },
                ds.IconButton { id = "ask-remove-" .. image.id, icon = "close", label = "Remove image", size = "sm", tone = "quiet",
                    disabled = waiting, on_click = function()
                        if live() and not waiting() then p.invoke({kind="remove_answer_image",stamp=d.stamp,image=image.id}) end
                    end },
            }
        end, { w_full=true,key=function(image)return image.id end })
    end
    local function tabs()
        if count < 2 then
            local label = if questions[1] then trimmed(questions[1].header) else ""
            return ds.Text { if label ~= "" then label elseif count == 1 then "Question" else "Form",
                style = "caption", weight = "$font.weight.semibold", tone = "secondary", truncate = true, min_w = 0 }
        end
        local function compact()
            return (frame.width or 0) < last * 86 + 34
        end
        local list = {}
        for i=1,last do
            local q = questions[i]
            local title = if q then trimmed(q.header) else "Review"
            local label = if not q then "Review" elseif title ~= "" then title else "Question " .. i
            local function active() return tab:get() == i end
            list[i] = ui.row {
                role = "tab", id = "ask-tab-" .. i, label = label, tooltip = label, selected = active,
                px = "$space.2", h = 26, gap = "$space.1", min_w = 26, shrink = if q then 1 else 0,
                items = "center", rounded = "$radius.md", cursor = "pointer",
                bg = function() return if active() then "$zeron.secondary.bg" else "#00000000" end,
                hover = { bg = "$hover" }, on_click = function() go(i) end,
                if q then ui.show(function() return not compact() and answers[i].filled() end, function()
                    return ui.div {color="$accent",ds.Icon {name="check",size=12}}
                end,function()
                    return ds.Text { tostring(i), style="label", color=function()
                        if answers[i].filled() then return "$accent" end
                        return if active() then "$text.primary" else "$text.tertiary"
                    end }
                end) else nil,
                ds.Text { function()
                    if not q then return label end
                    return if compact() then "" elseif title == "" then "Question" else title
                end, min_w = 0, truncate = true, style = "caption",
                    weight = "$font.weight.medium", color = function()return if active() then "$text.primary" else "$text.secondary" end },
            }
        end
        return ui.row { role = "tablist", label = "Questions", min_w = 30 * count + 60, gap = "$space.1", items = "center", table.unpack(list) }
    end

    local function optionLabel(o)
        return if recommended(o) then trimmed((string.gsub(o.label, "%(Recommended%)%s*$", ""))) else o.label
    end
    local function detail(i, k, wide)
        local o = questions[i].options[k]
        local _, text = Details.description(o.description)
        return ui.column { id = "ask-detail-" .. i .. "-" .. k, w_full = true, min_w = 0,
            gap = "$space.2", px = "$space.2", py = "$space.2",
            if wide then ds.Text { optionLabel(o), weight = "$font.weight.semibold", wrap = true, w_full = true } else nil,
            if text and text ~= "" then read(text, i .. "-" .. k) else nil,
        }
    end
    local function option(i, k, o, paired, stacked)
        local q, a = questions[i], answers[i]
        local entry = a.comments[k]
        local function checked() return a.checked(k) end
        local function border()
            if showRow(i, k) then return "$accent" end
            return if checked() then "$zeron.composer.option.ring" else "#00000000"
        end
        local ref = ui.ref()
        rows[k] = ref
        local id = i .. "-" .. k
        local rec = recommended(o)
        local label = optionLabel(o)
        local description = if a.rich then Details.description(o.description) else o.description
        local role = if q.multi_select then "checkbox" else "radio"
        local function pick()
            if not waiting() and live() then a.pick(k, true) go(i, k) end
        end
        return ui.column {
            w_full = not paired, grow = if paired then 1 else 0, basis = if paired then 0 else nil,
            min_w = 0, rounded = "$zeron.composer.option.radius", border = 1, border_color = border,
            bg = function() return if checked() then "$zeron.tone.accent.wash" else "#00000000" end,
            hover = { bg = "$hover" },
            ui.row { ref = ref, w_full = true, min_w = 0, items = "center", pr = "$space.1",
                if a.rich then ui.div { id = "ask-check-" .. id, role = role, label = o.label, checked = checked,
                    w = 32, shrink = 0, items = "center", justify = "center", cursor = "pointer",
                    self = "stretch", on_click = pick,
                    mark(q.multi_select, checked),
                } else nil,
                ui.row { id = "ask-option-" .. id, role = if a.rich then "button" else role,
                    checked = if a.rich then nil else checked, label = if a.rich then "Preview " .. label else o.label,
                    cursor = "pointer", gap = "$space.2", grow = 1, min_w = 0, items = "center",
                    pl = if a.rich then 0 else "$space.2", py = "$space.1", min_h = 32,
                    on_click = if a.rich then function() go(i, k) end else pick,
                    if not a.rich then mark(q.multi_select, checked) else nil,
                    if k <= 9 then ds.Text { tostring(k), tone = "tertiary", style = "label", tabular = true } else nil,
                    ui.column { min_w = 0, grow = 1,
                        ui.row { w_full = true, items = "center", flex_wrap = true, gap = "$space.1",
                            ds.Text { label, wrap = true, min_w = 0, style = "body", weight = "$font.weight.medium" },
                            if rec then ds.Text { "Recommended", tone = "accent", style = "label" } else nil },
                        if description and description ~= "" then
                            ds.Text { description, style = "caption", opacity = 0.9, wrap = true,
                                w_full = true, min_w = 0 } else nil,
                    },
                },
                ds.IconButton { id = "ask-comment-" .. id, icon = "chat-round-line",
                    label = "Comment on " .. label, tooltip = "Comment  N", size = "sm", tone = "quiet",
                    lit = function() return entry.open:get() or trimmed(entry.text:get()) ~= "" end,
                    disabled = waiting,
                    on_click = function()
                        if entry.open:peek() then entry.open:set(false) go(i,k) else edit(i,k) end
                    end },
            },
            ui.show(entry.open, function()
                local editing = entry.editing
                entry.editing = nil
                return ui.row { w_full = true, min_w = 0, px = "$space.2", pb = "$space.2", gap = "$space.1", items = "start",
                    ui.column { grow = 1, min_w = 0, basis = 0,
                        p.comment(c,d,entry.text,"Add a comment",id,{
                            reply=Media.ask(d,i,k,o.label),ref=entry.ref,sensitive=entry.sensitive,autofocus=editing and not p.pending(),on_key=function(e)return inputKey(e,nil)end,
                        }) },
                }
            end),
            if stacked and o.description and o.description ~= "" then
                ui.show(function() return cursor:get() == k end, function() return detail(i,k,false) end) else nil,
        }
    end
    local function page(i, mode)
        local q = questions[i]
        local paired, wide, stacked = mode == "paired", mode == "wide", mode == "stacked"
        local rows = {}
        for k = 1, #q.options, if paired then 2 else 1 do
            if paired and q.options[k+1] then
                table.insert(rows,ui.row { w_full = true, min_w = 0, gap = "$space.1", items = "stretch",
                    option(i, k, q.options[k], true), option(i, k+1, q.options[k+1], true) })
            else table.insert(rows,option(i,k,q.options[k],false,stacked)) end
        end
        -- A shorter preview must not pull the next choice away from the
        -- pointer. Reserve only the measured row, and only during hover.
        local split, held = ui.ref(), ui.use_state(0)
        local choices = ui.column { w_full = not wide, min_w = 0, gap = "$zeron.space.hair",
            on_press = if wide then function() held:set(split.height or 0) end else nil,
            on_hover = if wide then function(inside) if not inside then held:set(0) end end else nil,
            grow = if wide then 3 else 0, basis = if wide then 0 else nil,
            role = if q.multi_select then "group" else "radiogroup", label = q.question, table.unpack(rows) }
        return ui.column { w_full = true, min_w = 0, gap = "$space.1",
            ui.column { id = "ask-question-" .. i, w_full = true, px = "$space.2", pb = "$space.1",
                on_click = function() focus(frame) end,
                read(wording(q), tostring(i)) },
            if wide then ui.row { ref = split, w_full = true, min_w = 0, min_h = function() return held:get() end,
                items = "stretch", gap = "$space.3",
                choices,
                ui.div { w = 1, shrink = 0, bg = "$border" },
                ui.presence(function()
                    local k = cursor:get()
                    return if q.options[k] then tostring(k) else nil
                end, function(k) return detail(i, tonumber(k), true) end, { grow = 4, basis = 0, min_w = 0 }),
            } else choices,
        }
    end
    local function review()
        local list = {}
        for i,q in ipairs(questions) do
            local a = answers[i]
            local function summary()
                local answer = a.response()
                local out = {}
                for _, label in ipairs(answer.selected or {}) do
                    local note = answer.comments and answer.comments[label]
                    table.insert(out, if note then label .. " · " .. note else label)
                end
                if answer.other then table.insert(out, answer.other) end
                if #out > 0 then return Media.summary(table.concat(out, "\n"), p.now:get().images) end
                return if a.hasOtherImage() then "Image attached" else "Unanswered"
            end
            rows[i] = ui.ref()
            list[i] = ui.row {
                id = "ask-review-row-" .. i, ref = rows[i], role = "button", label = q.question,
                w_full = true, items = "center", gap = "$space.2", px = "$space.2", py = "$space.1",
                hover = { bg = "$hover" }, cursor = "pointer", rounded = "$radius.md",
                border = 1, border_color = function()return if showRow(last, i) then "$accent" else "#00000000" end,
                on_click = function() go(i) end,
                ds.Text { tostring(i), style="label",tone="tertiary" },
                ui.column { min_w = 0, grow = 1,
                    ds.Text { wording(q), wrap = true, w_full = true, weight = "$font.weight.medium" },
                    ds.Text { summary, style = "caption", tone = "secondary", wrap = true, w_full = true },
                },
                ds.Icon {name = "alt-arrow-right",size=14},
            }
        end
        return ui.column { id = "ask-review", w_full = true, gap = "$space.1", table.unpack(list) }
    end
    local function own(i)
        local q = questions[i]
        if not q or not q.allow_other then return ui.div {} end
        local a = answers[i]
        return ui.row { min_w = 0, w_full = true, gap = "$space.1", items = "center",
            ui.row { min_w = 0, grow = 1, basis = 0, rounded = "$radius.md", border = 1, border_over = true,
                border_color = function()return if showRow(i,#q.options+1) then "$accent" else "#00000000" end,
                Voice.field({ reply=Media.ask(d,i,"other"),input_id="ask-other-"..i, input_ref=a.ownRef, name="Other answer",
                    placeholder="Other answer",value=a.own,size="sm",grow=1,
                    on_focus_change=function(here)if here then cursor:set(#q.options+1) end end,
                    on_key=function(e)return inputKey(e,a)end },
                    "answer-"..d.stamp.."-"..i,false,function()return sent:get() end,{decision=d.stamp,source=d.source,sensitive=a.sensitive}) },
        }
    end
    local function pageKey()
        local i = tab:get()
        local q = questions[i]
        if not q then return if count > 0 then "review" else nil end
        if answers[i].rich then return i .. (if (frame.width or 0) >= 660 then "-wide" else "-stacked") end
        local paired = (frame.width or 0) >= 495 and #q.options > 1
        for k,o in ipairs(q.options) do
            if (o.description or "") ~= "" or (utf8.len(o.label) or #o.label) > 34 or answers[i].comments[k].open:get() then paired = false end
        end
        return i .. (if paired then "-paired" else "-list")
    end
    local function multiple() return p.tasks~=nil and #c.j().decisions>1 end
    local function heading()
        local slot = ui.ref()
        local from = d.requester or (if d.owner~=c.j().session_id then p.origin() else nil)
        return ui.row { grow = 1, basis = 0, min_w = 0, items = "center", gap = "$space.1",
            tabs(),
            ui.row { ref=slot, grow=1, basis=0, min_w=0, justify="end",
                if from and from ~= "" then ds.Text { from, style="caption",tone="secondary",tooltip=from,
                    truncate=true,min_w=0,max_w=function()return slot.width or 0 end } else nil,
            },
        }
    end
    return ui.column {
        id = "ask-card", w_full = true, min_w = 0, ref = frame, focusable = true, relative = true,
        px = "$space.3", pt = "$space.2", pb = "$space.2", gap = "$space.1", focus = { outline = 0 },
        bg = if p.tasks then nil else "$surface.overlay", rounded = "$radius.lg",
        on_mount = if count > 0 and p.first then function(el) el:focus() end else nil,
        on_focus = function()focused:set(true)end,
        on_blur = function()focused:set(false)end,
        on_key = key,
        ui.row { w_full=true,min_w=0,items="center",gap="$space.1",
            if p.tasks then ui.show(multiple,p.tasks,heading) else heading(),
            if p.tasks then ds.IconButton { id="ask-collapse",icon="alt-arrow-down",label="Collapse question",
                size="sm",tone="quiet",on_click=release } else nil,
        },
        if p.tasks and count>1 then ui.show(multiple,tabs) else nil,
        ui.show(function() return p.now:get().issue~=nil and d.source~=c.state:get().token end, function()
            return ds.Text {function() return p.now:get().issue or "" end, tone="danger",style="caption",wrap=true}
        end),
        ui.scroll { id="ask-scroll", w_full=true, offset=offset, max_h=cap,
            fade={6,10}, fade_overflow=true,
            -- The answer can grow on a page change or while typing. Reflow the
            -- outer composer even when the scroll's upper bound did not change.
            h=function()
                local height = body.height or 0
                return if height > 0 then math.min(cap(),height) else nil
            end,
            ui.column {ref=body, w_full=true, shrink=0, gap="$space.1",
                if count == 0 and not d.layout and d.title ~= "" then
                    ds.Text {d.title,style="body",weight="$font.weight.medium",wrap=true,w_full=true} else nil,
                form,
                ui.presence(pageKey,function(mode)
                    return if mode=="review" then review() else page(tab:peek(),string.match(mode,"-(%a+)$"))
                end,{w_full=true}),
                images(),
            },
        },
        ui.row {id="ask-reply-row",ref=footer,w_full=true,items="center",gap="$space.1",min_w=0,flex_wrap=true,justify="end",
            ui.presence(function()
                local i = tab:get()
                return if questions[i] and questions[i].allow_other then tostring(i) else nil
            end,function(i) return own(tonumber(i)) end,{grow=1,basis=258,min_w=0}),
            ui.show(function()
                local q = questions[tab:get()]
                return q and q.multi_select and not q.allow_other
            end,function()return ds.Text {"Select any",style="caption",tone="secondary"}end),
            ui.div {grow=if count==0 then 1 else 0},
            ui.row {items="center",justify="end",gap="$space.1",shrink=0,
            ds.Button {"Discard",id="ask-decline",size="sm",tone="ghost",disabled=waiting,on_click=function()submit(true)end},
            ui.show(function()return tab:get()>1 end,function()
                return ds.Button {"Back",id="ask-back",size="sm",tone="secondary",disabled=waiting,
                    on_click=function()go(tab:peek()-1)end}
            end),
            ui.show(function()return tab:get()==last end,function()
                return ds.Button {function() return if sent:get() then "Sending…" else "Submit" end,id="submit-"..d.stamp,
                    size="sm",tone="primary",disabled=waiting,on_click=advance}
            end,function()
                return ds.Button {"Next",id="ask-next",size="sm",tone="primary",disabled=waiting,on_click=advance}
            end),
            },
        },
        edge.handle,
    }
end)
