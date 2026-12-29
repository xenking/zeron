-- The Inbox and shared folders live in the active Zeron window. Opening
-- them never creates a session, launches a daemon, or changes the draft.
local ds = require("@ds")
local feedback = require("@app/screens/chat/feedback_voice")
local state = ui.shared("astra", {})
local panel = ui.shared("astra.panel", "")
local section = ui.shared("astra.rig.place", "")
local target = ui.shared("astra.rig.anchor", nil)
local options = {
    { value = "Inbox", label = "Inbox", icon = "inbox" },
    { value = "Files", label = "Files", icon = "folder-with-files" },
    { value = "Replies", label = "Your replies", icon = "chat-round-line" },
    { value = "Sent", label = "Sent to agents", icon = "arrow-up-right" },
    { value = "Messages", label = "Agent messages", icon = "chat-round-line" },
    { value = "Agents", label = "Agents", icon = "users-group-rounded" },
    { value = "People", label = "People", icon = "user-rounded" },
    { value = "Press", label = "Press", icon = "document" },
    { value = "Fleet", label = "Fleet", icon = "remote-server" },
    { value = "Work", label = "Work", icon = "checklist" },
    { value = "Requests", label = "Core requests", icon = "check-circle" },
}
local mail = { Inbox = true, Sent = true, Messages = true, Replies = true }
local M = { section = section }
local trail = {}
local returning = false
local function fire(op, arg)
    ui.invoke("astra", {op = op, arg = arg, token = state:peek().token})
end

function M.active()
    return section:get() ~= ""
end
function M.close()
    if section:peek() == "" then return end
    table.clear(trail)
    section:set("")
    target:set(nil)
    fire("rig_place", {value=""})
end
function M.go(name, link, restore)
    if name == "Chat" or name == "" then M.close() return end
    if name == "Fleet" or name == "Work" or name == "Requests" then
        M.close()
        require("@app/screens/shell/jcode").show(if name == "Requests" then "Inbox" else name)
        return
    end
    if name == section:peek() and link == target:peek() then
        if name == "Inbox" then ui.shared("astra.mail.reset",0):add(1) end
        return
    end
    local old = section:peek()
    returning = restore == true
    if not returning then
        if link ~= nil and old ~= "" and old ~= name then
            table.insert(trail, { section=old, link=target:peek() })
        else
            table.clear(trail)
        end
    end
    panel:set("")
    fire("rig_place", {value=name})
    target:set(link)
    section:set(name)
end
function M.back()
    if not M.active() then return false end
    local previous = table.remove(trail)
    if previous then M.go(previous.section, previous.link, true) else M.close() end
    return true
end
local function selected()
    return if mail[section:get()] then "Inbox" else section:get()
end
local badge = ui.shared("astra.rig.badge", "")
ui.effect(function()
    local s = state:get().rig_mail
    if s and s.ready and not s.busy and s.layer == "current" then
        local n = #(s.items or {})
        badge:set(if s.notice ~= "" or n == 0 then "" else tostring(n) .. (if s.bounded then "+" else ""))
    end
end)
M.pages = ui.computed(function()
    local page = selected()
    return {
        {plugin="openrig", id="Inbox", title="Inbox", icon="inbox", badge=badge:get(), selected=page=="Inbox"},
        {plugin="openrig", id="Files", title="Files", icon="folder-with-files", selected=page=="Files"},
    }
end)

local function voice(id, value, props)
    return feedback.role({id="mail/" .. id, input="Comment", mail=true}, value, props)
end
local function entry()
    local name = section:get()
    for _, item in ipairs(options) do
        if item.value == name then return item end
    end
    return options[1]
end
local kit = {
    state=state, fire=fire, go=M.go, voice=voice, returning=function() return returning end,
    section=function() return section:get() end, ref=function() return target:get() end,
}

local content = ui.component(function()
    local dropdown = ui.use_state("")
    local function screen()
        local name = selected()
        if name == "Inbox" or name == "Files" then return name end
        if name ~= "" then return "Reader" end
        return nil
    end
    return ui.column {
        id="rig-place", grow=1, basis=0, min_w=0, min_h=0, h_full=true,
        rounded="$zeron.inset.radius", overflow="hidden", pointer_events="auto",
        bg="$zeron.inset.bg", border=1, border_color="$zeron.inset.edge",
        ui.row { w_full=true, items="center", h=40, shrink=0, gap="$space.2", px="$space.2",
            ds.IconButton { id="rig-place-back", icon="alt-arrow-left", label="Go back", tooltip="Back  Esc",
                size="sm", tone="quiet", on_click=M.back },
            ui.presence(function() return entry().icon end, function(icon)
                return ds.Icon { name=icon, size=15 }
            end),
            ds.Text { function() return entry().label end, weight="$font.weight.semibold", grow=1, min_w=0, truncate=true },
            ds.Dropdown {
                value=dropdown, items=options, label="OpenRig", search=false, width=201,
                placement={ side="bottom", align="end", offset=6 },
                trigger=function(menu)
                    return ds.Button { label="OpenRig", id="rig-places", size="sm", tone="ghost", gap="$space.1", on_click=menu.toggle,
                        ds.Text { "OpenRig", tone="secondary", style="caption" }, ds.Icon { name="alt-arrow-down", size=12 } }
                end,
                on_choose=function(value) M.go(value) end,
            },
        },
        ui.div {w_full=true,h=1,bg="$zeron.inset.edge",shrink=0},
        ui.show(function() return (state:get().notice or "") ~= "" end,function()
            return ds.Text { function() return state:get().notice end, tone="danger", wrap=true, w_full=true, style="caption", p="$space.2" }
        end),
        ui.presence(screen,function(page)
            if page == "Inbox" then return require("@app/screens/rig/mail")(kit) end
            if page == "Files" then return require("@app/screens/rig/files")(kit) end
            return require("@app/screens/rig/press")(kit)
        end),
    }
end)

function M.tab()
    return ui.show(M.active,function()
        return ui.row {
            id="rig-place-tab", role="tab", selected=true, label=function()return entry().label end,
            rounded="$radius.lg", bg="$zeron.selected.flat.bg", h=28, items="center", gap="$space.1",
            pl="$space.2", pr="$space.1", shrink=0,
            ui.presence(function() return entry().icon end, function(icon)
                return ds.Icon { name=icon, size=14 }
            end),
            ds.Text { function() return entry().label end, style="caption", weight="$font.weight.medium" },
            ds.IconButton { id="rig-close-tab", label="Close OpenRig tab", tooltip="Close", icon="close", size="sm",
                w=18, h=18, tone="quiet", on_click=M.close },
        }
    end)
end

function M.view()
    return ui.show(M.active, function() return content({}) end)
end
return M
