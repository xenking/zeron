-- One native work panel for a draft chip, a received image or a tool gallery.
-- A delayed read cannot switch the item back or reopen a dismissed panel.
local ds = require("@ds")
local lightbox = require("@ds/lightbox")
local desktop = ui.shared("astra", {})
local panel = ui.shared("astra.panel", "")
local revision = ui.state("chat.media.preview", 0)
local current
local answer = ui.shared("chat.preview.answer", false)
local M = {}

local function close()
    if panel:peek() == "Preview" then panel:set(if current then current.back else "") end
    current = nil
end

local function selectItem(items, index, back)
    local item = items[index]
    if not item then return end
    local s = desktop:peek()
    if not s or not s.token or (item.token and s.token ~= item.token) then return end
    if item.valid and not item.valid(s) then return end
    current = { items = items, index = index, back = back, token = s.token }
    ui.batch(function()
        answer:set(back == "Decision")
        revision:add(1)
        panel:set("Preview")
    end)
end

function M.open(items, index)
    local back = panel:peek()
    if back == "Preview" then back = current and current.back or "" end
    if back ~= "Decision" and back ~= "Files" and back ~= "Git" and back ~= "Report" and back ~= "Queue" then back = "" end
    selectItem(items, index or 1, back)
end

function M.install()
    ui.effect(function()
        revision:get()
        local s = desktop:get()
        if panel:get() ~= "Preview" then current = nil answer:set(false) return end
        if not current or current.token ~= s.token then current = nil close() return end
        local item = current.items[current.index]
        if item.valid and not item.valid(s) then close() end
    end)
end

function M.key(e)
    if not current or panel:peek() ~= "Preview" or lightbox.is_open() then return false end
    if e.key == "Escape" then close() return true end
    return false
end

local function page()
    local active = current
    if not active then return ui.div {} end
    local index, items = active.index, active.items
    local item = items[index]
    local ready = ui.use_state(if item.src then { src = item.src } else nil)
    local fit = ui.use_state(true)
    if not item.src and item.read then
        local function update(body)
            if current == active then ready:set(body or {}) end
        end
        item.read(false):after(update, function() update({}) end)
    end
    local function expand()
        local value = ready:peek()
        if not value or not value.src or current ~= active then return end
        lightbox.open({ { name = item.name, src = value.src } }, 1)
    end
    local function step(delta)
        if current == active then selectItem(items, index + delta, active.back) end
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
    return ui.column { id = "media-preview", w_full = true, min_h = 0, grow = 1, basis = 0, gap = "$space.2",
        ui.row { w_full = true, items = "center", gap = "$space.2", shrink = 0,
            ds.Icon { name = if item.kind == "image" then "gallery" else "document", size = 16, color = "$text.secondary" },
            ui.text { item.name, literal = true, truncate = true, grow = 1, min_w = 0, weight = "$font.weight.semibold" },
            ui.show(function() local r = ready:get() return r and r.src ~= nil end, function()
                return ds.IconButton { icon = "expand-arrows", label = "Expand image", tone = "quiet", on_click = expand }
            end),
            ds.IconButton { icon = "close", label = "Close preview", tone = "quiet", on_click = close } },
        ui.div { h = 1, w_full = true, bg = "$border", shrink = 0 },
        ui.column { id = "preview-viewport", w_full = true, grow = 1, basis = 0, min_h = 0, overflow = "hidden",
            ui.show(function() return ready:get() ~= nil end, function()
                local r = ready:peek()
                if r.src then return picture(r.src) end
                if r.text then
                    return ui.scroll { w_full = true, h_full = true,
                        ui.text { r.text, literal = true, selectable = true, w_full = true, wrap = true,
                            text_size = "$font.size.sm", font = "$font.mono" } }
                end
                return ds.Text { if r.size then tostring(r.size) .. " bytes" else "Preview unavailable", tone = "muted" }
            end, function() return ds.Skeleton { w_full = true, h = 96 } end) },
        ui.row { w_full = true, shrink = 0, justify = "center", items = "center", gap = "$space.2",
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
                    if current == active then close() item.remove() end
                end } else nil } }
end

function M.inspector()
    return ui.presence(function() return tostring(revision:get()) end, page,
        { w_full = true, grow = 1, basis = 0, min_h = 0 })
end

return M
