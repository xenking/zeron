-- Studio gives us a reading copy with individual, typed navigation targets.
-- Nothing on a Press page can load a web view or trigger an agent operation.
local ds = require("@ds")
local C = require("@app/screens/rig/mail/common")
local kinds = { ["front-page"] = "Front page", journal = "Journal", post = "Post" }
local icons = { Press = "document", People = "user-rounded", Agents = "users-group-rounded" }
local empty = { Press = "No issues found", Agents = "No agents", People = "No people" }

local function dateLine(r)
    return C.join(C.nonempty(r.day, r.date), C.nonempty(r.stream, kinds[r.kind]), r.author)
end
local function link(id, text, icon, fn)
    return ds.Button { id = id, size = "sm", tone = "secondary", gap = "$space.1", label = text,
        on_click = fn, ds.Icon { name = icon, size = 14 }, ds.Text { text, max_w=185, truncate=true } }
end

return ui.component(function(p)
    local query = ui.use_state("")
    local function state() return p.state:get().rig_press or {} end
    local function busy() return state().busy == true end
    local function article() return state().detail end
    local function press() return p.section() == "Press" end
    local function load()
        p.fire("rig_press", {action="load",query=if press() then query:peek() else ""})
    end
    local last
    ui.effect(function()
        local name = p.section()
        if not icons[name] or name == last then return end
        last = name
        if not p.returning() then load() end
    end)
    local rows = ui.computed(function()
        local list = {}
        local search = if press() then "" else string.lower(query:get())
        for i, row in ipairs(state().items or {}) do
            if search == "" or string.find(string.lower(row.title.." "..(row.summary or "")),search,1,true) then
                table.insert(list, { item=row, id=row.id, index=i })
            end
        end
        return list
    end)
    local function directoryEntry(r)
        local item = r.item
        local row = if item.agent then ui.button else ui.row
        return row {
            id="rig-agent-"..r.index, label=item.title, rounded="$radius.lg",
            hover=if item.agent then {bg="$hover"} else nil, cursor=if item.agent then "pointer" else nil,
            on_click=if item.agent then function()
                if not busy() then p.fire("rig_press",{action="open",id=item.id}) end
            end else nil,
            w_full=true, gap="$space.3", items="center", px="$space.3", py="$space.3",
            C.badge(item.title, false),
            ds.Text { item.title, grow=1, min_w=0, wrap=true, selectable=true, weight="$font.weight.medium" },
            ds.Text { item.summary, style="caption", tone="secondary", max_w=200, truncate=true },
            if item.agent then ds.Icon { name="alt-arrow-right", size=14 } else nil,
        }
    end
    local function story(r)
        local item = r.item
        if not item.kind then return directoryEntry(r) end
        return ui.button {
            id="rig-press-row-"..r.index, label=item.title, w_full=true, rounded="$radius.lg", p="$space.3",
            hover={bg="$hover"}, active={bg="$pressed"}, cursor="pointer", items="center", gap="$space.3",
            on_click=function()
                if not busy() then p.fire("rig_press",{action="open",id=item.id}) end
            end,
            ui.column { grow=1, min_w=0, gap="$space.1",
                ds.Text { dateLine(item), style="caption", tone="secondary", w_full=true, truncate=true },
                ds.Text { item.title, weight="$font.weight.semibold", w_full=true, wrap=true },
                if item.summary ~= "" then C.muted(item.summary) else nil,
            },
            ds.Icon { name="alt-arrow-right", size=14 },
        }
    end
    local function agent(item)
        local tabs = { w_full=true, gap="$space.1", items="center", flex_wrap=true }
        for _,entry in ipairs({ {"conversation","Conversation"}, {"current","Requests"}, {"decided","History"} }) do
            local mode = entry[1]
            table.insert(tabs, ds.Button { entry[2], id="rig-agent-"..mode, size="sm",
                tone=if mode==item.mode then "secondary" else "ghost", disabled=busy,
                on_click=function()
                    p.fire("rig_press",{action="open",id=item.id,mode=mode})
                end })
        end
        local list = { w_full=true, gap="$space.4", p="$space.3",
            ui.row { w_full=true, items="center", gap="$space.2", C.badge(item.title,false),
                ds.Text { item.title, weight="$font.weight.semibold", grow=1, min_w=0, truncate=true },
                ds.Text { item.summary, style="caption", tone="secondary", max_w=200, truncate=true } },
            ui.row(tabs),
        }
        for i,r in ipairs(item.thread or {}) do
            table.insert(list,ui.column { w_full=true, gap="$space.1",
                ds.Text { r.title, weight="$font.weight.medium", w_full=true, wrap=true },
                if r.text and r.text~="" then ds.Text { r.text, w_full=true, selectable=true, wrap=true } else nil,
                if r.ref and r.ref~="" then ui.row { w_full=true, justify="end",
                    link("rig-agent-request-"..i, r.ref, "inbox", function() p.go("Inbox",r.ref) end) } else nil,
            })
        end
        if #(item.thread or {})==0 then
            table.insert(list, C.muted(if item.mode=="conversation" then "No messages" else "No requests"))
        end
        return ui.column(list)
    end
    local function detail(item)
        if item.agent then return agent(item) end
        local buttons = { w_full=true, items="center", justify="end", gap="$space.2", flex_wrap=true, pt="$space.2" }
        for i,a in ipairs(item.body.links or {}) do
            table.insert(buttons,link("rig-press-link-"..i,a.label,if a.page=="Files" then "folder-with-files" elseif a.page=="Inbox" then "inbox" else "arrow-up-right",
                function() p.go(a.page,a.ref) end))
        end
        return ui.column { w_full=true, gap="$space.3", p="$space.3",
            ds.Text { dateLine(item), style="caption", tone="secondary", w_full=true, truncate=true },
            ds.Text { item.title, text_size="$font.size.xl", line_height="$font.line.xl", weight="$font.weight.semibold", wrap=true, selectable=true, w_full=true },
            if item.summary~="" and not string.find(item.body.text,item.summary,1,true) then C.muted(item.summary) else nil,
            ds.Text { item.body.text, wrap=true, selectable=true, w_full=true },
            if item.body.truncated then C.muted("Preview truncated") else nil,
            ui.row(buttons),
        }
    end
    local function toolbar()
        return ui.row { w_full=true, items="center", gap="$space.2", px="$space.2",
            ui.show(function() return article() ~= nil end,function()
                return ds.Button { id="rig-press-back", size="sm", tone="ghost", gap="$space.1",
                    ds.Icon { name="alt-arrow-left", size=13 },
                    ds.Text { if p.section()=="Agents" then "All agents" else "All issues" },
                    on_click=function() p.fire("rig_press",{action="back"}) end }
            end),
            ui.show(function() return not article() end,function()
                return ui.row { grow=1, min_w=0, gap="$space.1", items="center",
                    ds.TextField { input_id="rig-press-search", value=query, icon="search", name="Search", size="sm",
                        inputmode="search", grow=1, min_w=0, clearable=true, escape_clears=true,
                        placeholder=function() return "Search "..string.lower(p.section()) end,
                        on_commit=function() if press() and not busy() then load() end end },
                    ds.IconButton { id="rig-press-refresh", icon="refresh", size="sm", tone="quiet",
                        label="Refresh", tooltip="Refresh", on_click=load, disabled=busy },
                }
            end),
            ui.show(function() return article() ~= nil end, function() return ui.div { grow=1 } end),
            ui.show(function() return p.section()=="People" end,function()
                return link("rig-people-agents","View agents","users-group-rounded",function() p.go("Agents") end)
            end),
            ui.show(function() return p.section()=="Agents" end,function()
                return link("rig-agent-messages","Messages","chat-round-line",function() p.go("Messages") end)
            end),
        }
    end
    return ui.scroll { id="rig-reader", w_full=true, grow=1, min_h=0, basis=0,
        ui.column { w_full=true, items="center", px="$space.3", py="$space.4",
            ui.column { w_full=true, max_w=712, gap="$space.3",
                toolbar(),
                ui.show(function() return busy() or (state().notice or "") ~= "" end,function()
                    return C.muted(function() return if busy() then "Loading…" else (state().notice or "") end)
                end),
                ui.show(function() return not article() and not busy() and #rows:get()==0 and (state().notice or "")=="" end,function()
                    return ui.column { w_full=true, items="center", py="$space.5",
                        ds.Text { function() return empty[p.section()] or "" end, tone="secondary" } }
                end),
                ui.presence(function() local a=article() return if a then a.id .. (a.mode or "") else nil end,function()
                    return detail(article())
                end),
                ui.show(function() return not article() end,function()
                    return ui.column { w_full=true,
                        ui.each(rows,story,{ key=function(r) return r.id end, w_full=true, gap="$space.1" }),
                        ui.show(function() return (state().more or 0)>0 end,function() return C.muted("Refine search to see more.") end),
                    }
                end),
            },
        },
    }
end)
