local ds=require("@ds")
local M={}
local function line(s)
    return ds.Text {s,style="caption",tone="secondary",wrap=true,w_full=true,selectable=true}
end
local function title(s)
    return ds.Text {s,style="body",weight="$font.weight.semibold",wrap=true,w_full=true}
end
local function formatted(value,level)
    if type(value)~="table" then return tostring(value or "—") end
    local lines={}
    local keys={}
    for k in pairs(value) do table.insert(keys,k) end
    table.sort(keys,function(a,b)return tostring(a)<tostring(b)end)
    for _,key in ipairs(keys) do
        local v=value[key]
        local label=string.gsub(tostring(key),"_"," ")
        if type(v)=="table" and level<6 then
            table.insert(lines,string.rep("  ",level)..label.."\n"..formatted(v,level+1))
        elseif type(v)~="table" then
            table.insert(lines,string.rep("  ",level)..label.."    "..tostring(v))
        end
    end
    return table.concat(lines,"\n")
end
local function column(...)
    return ui.column {w_full=true,gap="$zeron.space.snug",...}
end
local function row(...)
    return ui.row {w_full=true,gap="$space.1",items="center",flex_wrap=true,...}
end
local function each(get,build,key)
    return ui.each(ui.computed(get),build,{key=key,gap="$zeron.space.tight",w_full=true})
end
local function card(...)
    return ui.column {p="$space.3",w_full=true,gap="$space.2",rounded="$radius.lg",bg="$zeron.secondary.bg",...}
end
local function field(state,label,submit,id)
    -- TextField also commits on blur. Saving a profile must never dial it.
    return ds.TextField {value=state,placeholder=label,w_full=true,input_id=id,
        on_key=if submit then function(e)
            if e.key=="Enter" then submit() return true end
            return false
        end else nil}
end
local approvals=require("@app/screens/chat/approvals")
function M.decisions(c)
    return approvals.decisions(c)
end

local function disclosure(label, id, content)
    local expanded=ui.use_state(false)
    return column(ui.button {id=id, label=label, h=32, w_full=true, items="center", direction="row",
        gap="$space.2", cursor="pointer", rounded="$radius.md", hover={bg="$hover"},
        on_click=function()expanded:toggle()end,
        ds.Icon {name=function()return if expanded:get() then "alt-arrow-down" else "alt-arrow-right" end,size=14},
        ds.Text {label,style="body",grow=1}},
        ui.show(expanded,content))
end

local function hosts(c)
    local target,relays,id=ui.use_state(""),ui.use_state(""),ui.use_state("")
    local alias,name=ui.use_state(""),ui.use_state("")
    local function machines()return c.state:get().machine_list or {}end
    local function ssh(save)
        c.fire("ssh",{alias=alias:peek(),save=save})
    end
    local function iroh(save)
        c.fire("iroh",{name=name:peek(),target=target:peek(),relays=relays:peek(),save=save})
    end
    local function external()
        if id:peek()~="" then c.open(id:peek()) end
    end
    return column(card(
        title(function()return c.state:get().name end),
        line(function()
            local j=c.j()
            local status=if j.status and j.status~="" then j.status elseif j.online then "Connected" else "Offline"
            local transport=(j.machine or {}).transport
            return if transport and transport~=c.state:get().name then transport.." · "..status else status
        end),
        ui.show(function()return c.j().online end,function()
            return row(c.button("Reconnect",function()c.fire("reconnect")end,"secondary"),
                c.button("Disconnect",function()c.fire("disconnect")end))
        end,function()
            return row(c.button("Connect",function()c.fire("connect")end,"secondary"))
        end),
        ui.show(function()return (c.j().machine or {}).can_restore end,function()
            return ui.show(function()return (c.j().machine or {}).restoring end,function()
                return line("Reading Desktop tabs…")
            end,function()
                return row(c.button("Restore Desktop tabs",function()c.fire("restore_tabs")end,"secondary"))
            end)
        end),
        ui.show(function()return (c.j().machine or {}).note~=nil end,function()
            return line(function()return (c.j().machine or {}).note or ""end)
        end)),
        each(machines,function(machine,index,now)
            return ui.show(function()return not now:get().current end,function()
                return row(c.button(machine.name,function()c.fire("host",{index=index,key=machine.key})end,"secondary"),
                    ui.show(function()
                        local s=c.state:get()
                        return s.new_draft and s.draft.text~="" and not s.draft.uncertain
                    end,function()
                        return c.button("Copy draft here",function()c.fire("host",{index=index,key=machine.key,copy_text=true})end,"ghost","copy-draft-"..index)
                    end))
            end)
        end),
        ui.show(function()return c.j().online and c.state:get().new_draft end,function()
            return column(title("Project"),field(c.cwd,"Absolute path on this host"),
                ui.show(function()return c.j().local_owner end,function()
                    return row(c.button("Browse…",function()c.fire("folder")end))
                end))
        end),
        ui.show(function()return c.j().online end,function()
            return disclosure("Open a session by ID","session-by-id",function()
                return column(field(id,"Session ID",external),row(c.button("Open session",external,"secondary")))
            end)
        end),
        disclosure("Connect with SSH","ssh-settings",function()
            return column(field(alias,"SSH alias or user@host",function()ssh(false)end,"ssh-alias"),
                line("Uses your SSH config and trusted hosts. Jcode must already be installed."),
                row(c.button("Connect with SSH",function()ssh(false)end,"secondary"),
                    c.button("Save profile",function()ssh(true)end)))
        end),
        disclosure("Connect with Iroh","iroh-settings",function()
            return column(field(name,"Name (optional)"),field(target,"Endpoint ID or ticket"),field(relays,"Relay URLs (optional)"),
                line("Uses your Jcode device and pairing permissions."),
                row(c.button("Connect with Iroh",function()iroh(false)end,"secondary"),
                    c.button("Save profile",function()iroh(true)end)))
        end),
        disclosure("Default machine for new chats","machine-default",function()
            return each(machines,function(machine,_,now)
                return row(title(machine.name),
                    ui.show(function()return now:get().default end,function()
                        return line("Default")
                    end,function()
                        return c.button("Set default",function()c.fire("default_host",{key=machine.key})end,"secondary")
                    end),
                    ui.show(function()return now:get().saved and not now:get().default end,function()
                        return c.button("Forget profile",function()c.fire("forget_host",{key=machine.key})end)
                    end))
            end,function(machine)return machine.key end)
        end),
        ui.show(function()return c.j().online end,function()
            return disclosure("Connection details","host-details",function()
                return column(line(function()return c.j().revision or c.j().server or ""end),
                    line(function()
                        return if (c.j().machine or {}).can_restore
                            then "Restore reads tabs and plain text drafts. Existing drafts stay local. Attached files and model settings are skipped."
                            else "Desktop tab restore is unavailable on this connection."
                    end),line(function()return table.concat(c.j().capabilities or {},", ")end))
            end)
        end))
end

local routes=require("@app/screens/chat/routes")
local function models(c)
    return routes.models(c)
end

local Pastes=require("@app/screens/chat/pastes")
local Results=require("@app/screens/chat/results")
local QueueItem=ui.component(function(p)
    local c,item=p.c,p.item
    local body=ui.use_state(item.text)
    local function action(kind,args)
        local a=args or {}
        a.id=item.id c.cmd(kind,a)
    end
    local function move(up)
        local ids={}
        for i,v in ipairs(c.j().queue) do ids[i]=v.id end
        local i=table.find(ids,item.id)
        if not i then return end
        local n=i+(if up then -1 else 1)
        if ids[n] then ids[i],ids[n]=ids[n],ids[i] c.cmd("reorder",{ids=ids}) end
    end
    local label=({after_yield="After turn",steer="Steer",queue="Queued",send="Send"})[item.mode] or item.mode
    return card(title(label..(if item.attachments>0 then " · "..item.attachments.." attached" else "")),
        if item.skill then line(item.skill) else nil,
        ds.TextArea {value=body,rows=2,max_rows=6,w_full=true},
        Pastes.previews(c,body,function()return item.pastes end),
        row(c.button("Save",function()action("edit",{text=body:peek()})end,"secondary"),
            c.button(if item.editing then "Resume" else "Hold",function()action("hold",{editing=not item.editing})end),
            c.button("Send now",function()action("interrupt")end),c.button("↑",function()move(true)end),c.button("↓",function()move(false)end)),
        row(c.button("Steer",function()action("mode",{mode="steer"})end),c.button("Delay",function()action("mode",{mode="after_yield"})end),
            c.button("Remove",function()action("remove")end,"danger")))
end)

local function topics(c)
    return column(
        title("Side questions"),
        ui.show(function()return c.j().session_id~=nil and c.has("side_questions_v1") and not c.state:get().managed end,function()
            return column(row(c.button("New side question",function()c.cmd("fork_topic")end,"secondary","new-side-question"),
                c.button("Refresh",function()c.cmd("details",{panel="topics"})end)),
                each(function()return c.j().topics or {} end,function(item)
                    local owner=c.state:peek().token
                    return card(title(function()return c.j().topic_titles[item.session_id] or "Untitled side question" end),
                        row(c.button("View answer",function()
                            if c.state:peek().token==owner and c.j().session_id==item.parent_session_id then
                                c.cmd("side",{action="open",id=item.session_id})
                                c.show("")
                            end
                        end,"secondary"), c.button("Continue topic",function()
                            if c.state:peek().token==owner and c.j().session_id==item.parent_session_id then c.open(item.session_id) end
                        end,"ghost")))
                end,function(item)return c.state:get().token.."/"..item.session_id end))
        end,function()return line("Open a personal session on a server with side questions.")end))
end
local function results(c)
    local function memory(row) return string.sub(row.role,1,7)=="Memory " end
    local function anyMemory()
        for _, row in ipairs(c.j().rows) do if memory(row) then return true end end
        return false
    end
    return column(
        Pastes.previews(c,c.text,function()return c.state:get().draft.pastes end),
        ui.show(anyMemory,function()
            return c.button(function()return if c.state:get().reveal_memory then "Hide memory contents" else "Reveal memory in this chat" end,
                function()c.fire("memory_visibility",{visible=not c.state:peek().reveal_memory})end)
        end),
        ui.show(function()return c.j().earlier end,function()
            return c.button("Load earlier",function()c.cmd("earlier")end)
        end),
        Results.tasks(c),
        each(function()
            local rows={}
            for _,r in ipairs(c.j().rows) do
                if r.role=="tool" or r.role=="assistant" or memory(r) or (r.detail or {}).ask then
                    table.insert(rows,{key=c.state:get().token.."/"..r.role.."/"..r.id, row=r})
                end
            end
            return rows
        end,function(item,_,current)
            local r=item.row
            local now=ui.computed(function()return current:get().row end)
            local function turn()
                c.show("Git")
                c.fire("workspace",{action="turn_diff",value=r.id})
            end
            return card(if r.role~="tool" then title(function()return now:get().role end) else nil,
                Results.detail(c,now,if r.role=="assistant" or r.role=="tool" then turn else nil))
        end,function(item)return item.key end))
end

local colors={"#8B82D4","#398EAF","#46A17D","#CA954B","#D26C83","#5985D5","#BB74B4","#919399"}
local function buckets(rows,total)
    local out,sum={},0
    for i,b in ipairs(rows or {}) do
        if type(b.tokens)=="number" and b.tokens>0 then
            local label=string.gsub(b.kind or b.name or "other","_"," ")
            table.insert(out,{name=label,tokens=b.tokens,color=colors[1+(i-1)%7]})
            sum+=b.tokens
        end
    end
    if total and total>sum then table.insert(out,{name="Other",tokens=total-sum,color=colors[8]}) end
    return out
end

local function meter(get)
    local parts=ui.computed(get)
    local key=function(r)return r.name.."/"..r.tokens..r.color end
    return column(ui.row {h=8,w_full=true,gap=1,rounded=4,
        ui.each(parts,function(r)
            return ui.div {h=8,basis=0,grow=r.tokens,bg=r.color}
        end,{key=key,direction="row"})},
        ui.each(parts,function(r)
            return ui.row {gap=8,items="center",w_full=true,
                ui.div {w=10,h=10,rounded=3,bg=r.color},
                ds.Text {r.name,grow=1,truncate=true},ds.Text {tostring(r.tokens),style="caption"}}
        end,{key=key,gap=4,w_full=true}))
end

local function context(c)
    local threshold=ui.state("threshold","")
    return column(title(function()return tostring(c.j().prompt_tokens or "—").." / "..tostring(c.j().budget or "—").." tokens"end),
        ui.show(function()local d=c.j().details return type(d)=="table" and d.categories~=nil end,function()
            return card(line(function()
                local d=c.j().details or {}
                local m=d.meter or {}
                return (if d.estimated then "Estimated" else "Reported").." · "..(m.route or d.model or "Current session")
            end),meter(function()local d=c.j().details or {} return buckets(d.categories,d.total_tokens)end),
            ui.show(function()local d=c.j().details or {} return d.conversation~=nil end,function()
                return column(title("Conversation"),meter(function()
                    local conv=(c.j().details or {}).conversation or {}
                    return buckets(conv.parts,conv.total_tokens)
                end),each(function()
                    local conv=(c.j().details or {}).conversation or {}
                    local rows={}
                    for _,part in ipairs(conv.parts or {}) do
                        if part.tools and #part.tools>0 then table.insert(rows,part) end
                    end
                    return rows
                end,function(part,_,now)
                    return column(title("Tool results"),meter(function()
                        local v=now:get()
                        return buckets(v.tools,v.tokens)
                    end))
                end,function(part)return part.kind end))
            end),
            line(function()
                local forecast=(c.j().details or {}).action_forecast or {}
                local measurement=forecast.compact_measurement
                if not measurement then return "No measured compaction yet" end
                local before,after=measurement.before_tokens,measurement.after_tokens
                local delta=after-before
                return "Last compaction   "..before.." → "..after.."   ("..(if delta>0 then "+" else "")..delta.." tokens)"
            end))
        end),
        row(c.button("Remeasure",function()c.cmd("details",{panel="context"})end),c.button("Compact now",function()c.cmd("compact")end,"secondary"),
            c.button("Preview Shake Tools",function()c.cmd("shake",{})end)),
        ui.show(function()local d=c.j().details return type(d)=="table" and type(d.confirmation)=="string" end,function()
            return c.button("Apply cleanup",function()c.cmd("shake",{confirmation=c.j().details.confirmation})end,"secondary")
        end),
        line(function()
            local d=c.j().details or {}
            local measurement=d.measurement
            if measurement then
                local change=measurement.after_tokens-measurement.before_tokens
                return "Shake   "..measurement.before_tokens.." → "..measurement.after_tokens.."   ("..
                    (if change>0 then "+" else "")..change.." tokens)"
            end
            local limit=d.effective_threshold or (d.meter and d.meter.compaction_threshold_tokens)
            if limit then return "Current threshold · "..limit.." tokens" end
            if d.kind=="preview" and d.cache_at_risk then return "Applying cleanup may invalidate the prompt cache." end
            return ""
        end),
        disclosure("Compaction settings","context-advanced",function()
            return column(field(threshold,"Compaction threshold in tokens"),
        c.button("Apply threshold",function()local n=tonumber(threshold:peek()) if n then c.cmd("threshold",{tokens=n}) end end),
        line(function()
            local d=c.j().details or {}
            if d.categories then return formatted({budget=d.meter,forecast=d.action_forecast,tools=d.on_demand_tools},0) end
            return formatted(d,0)
        end))
        end))
end

local skills = require("@app/screens/chat/skills")

local function swarm(c)
    return approvals.swarm(c,formatted)
end

function M.view(c)
    return ui.column {grow=1,basis=0,gap="$space.2",min_h=0,w_full=true,
        ui.scroll {grow=1,basis=0,w_full=true,
            ui.switch(c.panel,{
                Hosts=function()return hosts(c)end, Models=function()return models(c)end,
                Routing=function()return routes.routing(c)end, Cache=function()return routes.cache(c,formatted)end,
                Topics=function()return topics(c)end,
                Context=function()return context(c)end,Results=function()return results(c)end,
                Swarm=function()return swarm(c)end,Todos=function()return swarm(c)end,Skills=function()return skills.panel(c)end,
                Mode=function()return skills.panel(c)end,Tools=function()return skills.tools(c)end,
                Queue=function()
                    return column(ui.show(function()return c.j().rollout~=nil end,function()
                        return card(line(function()return c.j().rollout or ""end),
                            ui.show(function()return c.j().cancellable_rollout~=nil end,function()
                                local id=c.j().cancellable_rollout
                                return c.button("Cancel wait",function()c.cmd("cancel_rollout",{id=id})end)
                            end))
                    end),
                    ui.show(function()return c.j().unconfirmed_id~=nil end,function()
                        return card(line(function()
                            return if c.j().retry_ready then "Delivery unknown. Check the session before retrying." else "Waiting for the server to confirm the queued message."
                        end), row(
                            ui.show(function()return c.j().retry_ready end,function()
                                return c.button("Retry same ID",function()c.cmd("retry_queue",{id=c.j().unconfirmed_id})end)
                            end),
                            ui.show(function()return c.has("queued_prompt_mutations_v1") end,function()
                                return c.button("Remove from queue",function()c.cmd("remove",{id=c.j().unconfirmed_id})end)
                            end)))
                    end),
                    ui.show(function()return c.j().running and c.has("force_stop_turn_v1") and not c.state:get().managed end,function()
                        -- Scope confirmation to this running turn. Disposing the
                        -- running branch clears it even when the host is reused.
                        local stop=ui.use_state("")
                        return row(c.button("Force stop…",function()stop:set(c.state:peek().token)end,"danger"),
                            ui.show(function()return stop:get()==c.state:get().token end,function()
                                return row(c.button("Cancel",function()stop:set("")end),
                                    c.button("Confirm force stop",function()
                                        if stop:peek()==c.state:peek().token and c.j().running then c.cmd("stop") end
                                        stop:set("")
                                    end,"danger"))
                            end))
                    end),
                    c.button(function()return if c.state:get().draft.parked~="" then "Swap parked text" else "Park draft text" end,
                        function()c.fire("park")end),
                    c.button(function()return "Next message  ·  "..(({send="Send",queue="Queue",steer="Steer",after_yield="After turn"})[c.mode:get()] or "Send")end,function()
                        c.mode:set(({send="queue",queue="steer",steer="after_yield",after_yield="send"})[c.mode:peek()] or "send")
                    end,"secondary"),line(function()return if #c.j().queue==0 then "No queued messages" else "Server queue" end),
                        each(function()return c.j().queue end,function(item)return QueueItem {c=c,item=item}end,
                            function(r)return r.id..r.mode..tostring(r.editing)..r.text end))
                end,
            },function()
                return column(line(function()
                    local d=c.j().details or {}
                    if d.message and d.message~="" then return d.message end
                    if not c.j().session_id then return "Open a session to see usage." end
                    return if d.data then formatted(d.data,0) else "No usage reported yet."
                end))

            end)
        },
    }
end
return M
