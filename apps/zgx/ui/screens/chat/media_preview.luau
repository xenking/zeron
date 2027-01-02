-- The preview floats over the chat. It never opens or replaces a workspace
-- panel, so a split, a pinned report and the editor keep their own geometry.
local ds = require("@ds")
local lightbox = require("@ds/lightbox")
local seam = require("@ds/seam")
local desktop = ui.shared("astra", {})
local panel = ui.shared("astra.panel", "")
local revision = ui.state("chat.media.preview", 0)
local preferred = ui.persist("chat.jcode.preview_width", 0)
local current
local M = { preferred_width = preferred }

local function release(next_items)
    if not current or current.items == next_items then return end
    local item = current.items[current.index]
    if item.release then item.release() end
end

function M.close()
    if not current then return false end
    release(nil)
    current = nil
    revision:add(1)
    return true
end

function M.open(items, index)
    index = index or 1
    local item = items[index]
    if not item then return end
    local s = desktop:peek()
    if not s or not s.token or (item.token and s.token ~= item.token) then return end
    if item.valid and not item.valid(s) then return end
    release(items)
    current = { items = items, index = index, panel = panel:peek(), token = s.token }
    revision:add(1)
end

-- A transcript link is a read-only request. Only an explicit editor action
-- may switch Files tabs, issue an edit offer or replace the active document.
function M.project(session, ref, edit)
    local root, id, token = session.cwd, session.id, session.picture_owner
    if not root or root == "" or not token then return end
    local path = string.gsub(root, "/+$", "") .. "/" .. ref.path
    local ReplyImages = require("@app/screens/chat/reply_images")
    local function valid(s)
        local w = s.workspace
        return s.token == token and not s.managed and s.j.online and not s.j.read_only
            and s.j.session_id == id and s.j.working_dir == root and w and w.can_browse
            and not w.context_only and w.cwd == root and w.session == id
    end
    local name = string.match(ref.path, "[^/]+$") or ref.path
    if ref.line then
        name ..= ":" .. ref.line
        if ref.column then name ..= ":" .. ref.column end
        if ref.end_line then name ..= "–" .. ref.end_line end
    end
    local item = { name = name, kind = "file", token = token, valid = valid, reference = ref, edit = edit }
    local target = { chat = id, device = token }
    if ReplyImages.path(path) then
        -- Reopening a link must not reserve another bitmap for the same path.
        item.kind, item.path = "image", path
        item.pictures = ReplyImages.for_session(function()
            if valid(desktop:peek()) then return { id = id, device = token, cwd = root } end
            return nil
        end)
    else
        item.read = function() return ui.call("files.chat_text", { target = target, path = path }) end
    end
    M.open({ item })
end

function M.install()
    local route = require("@app/screens/shell/route")
    local places = require("@app/screens/rig")
    ui.effect(function()
        revision:get()
        if not current then return end
        local s = desktop:get()
        local item = current.items[current.index]
        if current.token ~= s.token or current.panel ~= panel:get() or (item.valid and not item.valid(s))
            or route.current:get().name == "settings" or places.active() then M.close() end
    end)
end

function M.key(e)
    return e.key == "Escape" and not lightbox.is_open() and M.close()
end

local function page()
    local active = current
    if not active then return ui.div {} end
    local index, items = active.index, active.items
    local item = items[index]
    local ready = ui.use_state(if item.src then { src = item.src } else nil)
    local fit = ui.use_state(true)
    if item.pictures then
        item.pictures.fetch(item.path)
        ui.effect(function()
            local shown = ready:peek()
            if current ~= active or (shown and shown.src) then return end
            local p = item.pictures.resolve(item.path)
            if p and p.state == "ready" then ready:set({ src = p.src })
            elseif not shown and (not p or p.state == "failed") then ready:set({}) end
        end)
    elseif not item.src and item.read then
        local function update(body)
            if current == active then ready:set(body or {}) end
        end
        item.read(false):after(update, function() update({}) end)
    end
    local function available()
        local r = ready:get()
        return r and (r.text ~= nil or r.src ~= nil)
    end
    local function expand()
        local value = ready:peek()
        if not value or not value.src or current ~= active then return end
        lightbox.open({ { name = item.name, src = value.src } }, 1)
    end
    local function step(delta)
        if current == active then M.open(items, index + delta) end
    end
    local function picture(src)
        return ui.show(fit, function()
            return ui.button { w_full = true, h_full = true, label = "Zoom in", id = "preview-fit",
                cursor = "pointer", on_click = function() fit:set(false) end,
                ui.image { src = src, label = item.name, fit = "contain", w_full = true, h_full = true } }
        end, function()
            local ok, w, h = pcall(ui.image_size, src)
            if not ok or not w or not h then w, h = 1200, 840 end
            return ui.scroll { w_full = true, h_full = true,
                ui.scroll_x { w_full = true, h = h, wheel_across = true,
                    ui.button { label = "Fit image", cursor = "pointer", w = w, h = h, shrink = 0,
                        on_click = function() fit:set(true) end,
                        ui.image { src = src, label = item.name, w = w, h = h, fit = "contain" } } } }
        end)
    end
    return ui.column { id = "media-preview", w_full = true, min_h = 0, grow = 1, basis = 0,
        focusable = true, focus = { outline = 0 }, on_mount = function(el) el:focus() end,
        ui.row { w_full = true, items = "center", gap = "$space.2", px = "$space.3", h = 42, shrink = 0,
            ds.Icon { name = if item.kind == "image" then "gallery" else "document", size = 16, color = "$text.secondary" },
            ui.text { item.name, literal = true, truncate = true, grow = 1, min_w = 0, weight = "$font.weight.semibold" },
            ui.show(function() local r = ready:get() return r and r.src ~= nil end, function()
                return ds.IconButton { icon = "expand-arrows", label = "Expand image", tooltip = "Expand image", tone = "quiet", on_click = expand }
            end),
            if item.edit then ui.show(available, function()
                return ds.IconButton { icon = "file-code", label = "Open in editor", tooltip = "Open in editor",
                    tone = "quiet", on_click = function()
                        if current ~= active or not item.valid(desktop:peek()) then return end
                        M.close()
                        item.edit()
                    end }
            end) else nil,
            ds.IconButton { icon = "close", label = "Close preview", tooltip = "Close preview  Esc", tone = "quiet", on_click = M.close } },
        ui.div { h = 1, w_full = true, bg = "$border", shrink = 0 },
        ui.column { id = "preview-viewport", w_full = true, p = "$space.3", grow = 1, basis = 0, min_h = 0, overflow = "hidden",
            ui.show(available, function()
                local r = ready:peek()
                if r.src then return picture(r.src) end
                if r.text and item.reference then
                    local Code = require("@ds/code_editor")
                    local ref = item.reference
                    return Code { value = ui.use_state(r.text), readonly = true, line_numbers = true, folding = false,
                        language = require("@ds/syntax").language(ref.path), label = item.name,
                        reveal = if ref.line then ui.use_state(ref) else nil, w_full = true, h_full = true }
                end
                return ui.scroll { w_full = true, h_full = true,
                    ui.text { r.text, literal = true, selectable = true, w_full = true, wrap = true,
                        text_size = "$font.size.sm", font = "$font.mono" } }
            end, function()
                return ui.show(function() return ready:get() ~= nil end, function()
                    local r = ready:peek()
                    return ds.Text { if r.size then tostring(r.size) .. " bytes" else "Preview unavailable", tone = "secondary" }
                end, function() return ds.Skeleton { w_full = true, h = 96 } end)
            end) },
        ui.row { w_full = true, shrink = 0, pb = "$space.2", justify = "center", items = "center", gap = "$space.2",
            if #items > 1 then ds.IconButton { icon = "alt-arrow-left", label = "Previous attachment", size = "sm",
                disabled = index == 1, on_click = function() step(-1) end } else nil,
            ui.show(function() local r = ready:get() return r and r.src ~= nil end, function()
                return ui.show(fit, function()
                    return ds.Button { "100%", size = "sm", tone = "ghost", on_click = function() fit:set(false) end }
                end, function()
                    return ds.Button { "Fit", size = "sm", tone = "ghost", on_click = function() fit:set(true) end }
                end)
            end),
            if #items > 1 then ds.IconButton { icon = "alt-arrow-right", label = "Next attachment", size = "sm",
                disabled = index == #items, on_click = function() step(1) end } else nil,
            if item.remove then ds.IconButton { icon = "trash-bin-minimalistic", label = "Remove " .. item.name,
                size = "sm", tone = "quiet", on_click = function()
                    if current == active then M.close() item.remove() end
                end } else nil } }
end

function M.overlay()
    local room = ui.ref()
    local minimum = 280
    local function maximum() return math.max(0, (room.width or 0) - 48) end
    -- Clamp the displayed size, not the stored preference. A narrow window
    -- or a temporary work panel must not overwrite a deliberate drag.
    local function clamp(w)
        local limit = maximum()
        return math.clamp(math.round(w), math.min(minimum, limit), limit)
    end
    local function width()
        local w = preferred:get()
        return clamp(if w > 0 then w else math.max(380, (room.width or 0) / 2))
    end
    local function resize(w) preferred:set(clamp(w)) end
    -- ZGX binds the slider range at mount. Rebuild only the handle when the
    -- available width changes, never the preview or its zoom state.
    local function handle(limit)
        local over, focused, drag = ui.use_state(false), ui.use_state(false), ui.use_state(nil)
        return ui.div { id = "preview-resize", absolute = true, left = -seam.REACH, top = 0, bottom = 0,
            w = seam.REACH * 2, items = "center", justify = "center", cursor = "col_resize",
            role = "slider", label = "Resize preview", min = minimum, max = limit, step = 12,
            value = width, on_change = resize, focusable = true, focus_on_press = false,
            focus = { outline = 0 },
            on_hover = function(inside) over:set(inside) end,
            on_focus = function() focused:set(true) end,
            on_blur = function() focused:set(false) end,
            on_key = function(e)
                if e.key == "Home" or e.key == "Enter" then preferred:set(0) return true end
                if e.key ~= "ArrowLeft" and e.key ~= "ArrowRight" then return false end
                resize(width() + (if e.shift then 48 else 12) * (if e.key == "ArrowLeft" then 1 else -1))
                return true
            end,
            on_press = function(e)
                if e.clicks == 2 then preferred:set(0) return end
                drag:set({ x = e.x, w = width() })
            end,
            on_pointer_move = function(e)
                local start = drag:peek()
                if start then resize(start.w + start.x - e.x) end
            end,
            on_release = function() drag:set(nil) end,
            ui.show(function() return over:get() or focused:get() or drag:get() ~= nil end, function()
                return ui.div { id = "preview-resize-grip", w = 3, h = 41, rounded = "$radius.full",
                    bg = "$text.tertiary", pointer_events = "none", aria_hidden = true }
            end) }
    end
    return ui.overlay { absolute = true, left = 0, right = 0, top = 0, bottom = 0, ref = room, pointer_events = "none",
        ui.show(function() revision:get() return current ~= nil end, function()
            return ui.div { id = "media-overlay", absolute = true, right = 0, top = 0, bottom = 0,
                w = function() return ui.raw(width(), "the preview's width inside the chat") end,
                rounded = "$zeron.inset.radius", shadow = "$shadow.lg", bg = "$zeron.menu.solid",
                -- Blank space must absorb clicks over the composer and both split lanes.
                pointer_events = "auto", focus_on_press = false, on_press = function() end,
                ui.column { w_full = true, h_full = true, rounded = "$zeron.inset.radius", overflow = "hidden",
                    border = 1, border_color = "$border",
                    ui.presence(function() return tostring(revision:get()) end, page,
                        { w_full = true, grow = 1, basis = 0, min_h = 0 }) },
                ui.presence(function()
                    local limit = maximum()
                    return if limit > minimum then limit else nil
                end, handle) }
        end) }
end

return M
