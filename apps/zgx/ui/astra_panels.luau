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
    local function current()
        for _,m in ipairs(machines()) do if m.current then return m end end
        return {name=c.state:get().name, current=true}
    end
    local function otherHosts()
        local list={}
        for i,m in ipairs(machines()) do
            if not m.current then
                local entry=table.clone(m)
                entry.index=i
                table.insert(list,entry)
            end
        end
        return list
    end
    local function preference(get)
        return ui.show(function()return get().key~=nil end,function()
            return ui.show(function()return get().default end,function()
                return ui.row {gap="$space.1",items="center",shrink=0,
                    ds.Icon {name="check",size=14,color="$zeron.tone.accent.ink"},
                    ds.Text {"Default",style="caption",tone="secondary"}}
            end,function()
                return c.button("Set default",function()c.fire("default_host",{key=get().key})end)
            end)
        end)
    end
    local function status()
        local j=c.j()
        local text=j.status
        if j.online and (not text or text=="" or text=="Idle") then text="Connected" end
        if not text or text=="" then text="Offline" end
        local transport=(j.machine or {}).transport
        if transport and transport~="This Mac" and transport~="Local" and not string.find(c.state:get().name,transport,1,true) then
            return transport.." · "..text
        end
        return text
    end
    local function sharing()
        local state=(c.j().machine or {}).sharing
        if state=="ready" then return "Tabs & drafts · Synced" end
        if state=="full" then return "Tabs & drafts · Storage full" end
        if state=="unavailable" then return "Tabs & drafts · Reconnect" end
        return "Tabs & drafts · Connecting…"
    end
    return column(card(
        ui.row {w_full=true,items="center",gap="$space.2",
            ds.Icon {name="remote-server",size=17,color="$zeron.tone.accent.ink"},
            ui.column {grow=1,min_w=0,title(function()return current().name end),line(status)},
            preference(current)},
        ui.show(function()return c.j().online end,function()
            return row(c.button("Reconnect",function()c.fire("reconnect")end,"secondary"),
                c.button("Disconnect",function()c.fire("disconnect")end))
        end,function()
            return row(c.button("Connect",function()c.fire("connect")end,"secondary"),
                ui.show(function()return c.j().can_start_jcode and c.j().status=="Offline"end,function()
                    return c.button("Start Jcode",function()c.fire("start_jcode")end,"primary","start-jcode")
                end))
        end),
        ui.show(function()return (c.j().machine or {}).sharing~=nil end,function()return line(sharing) end),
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
        ui.show(function()return #otherHosts()>0 end,function()
            return column(title("Other machines"),each(otherHosts,function(machine,_,now)
                local function get()return now:get()end
                local function switch(copy)
                    local m=get()
                    c.fire("host",{index=m.index,key=m.key,copy_text=copy})
                end
                return ui.column {id="machine-"..machine.index,w_full=true,px="$space.1",py="$space.1",rounded="$radius.lg",hover={bg="$hover"},
                    ui.row {items="center",gap="$space.1",w_full=true,
                        ui.button {label=machine.name,h=30,grow=1,min_w=0,cursor="pointer",direction="row",items="center",
                            gap="$space.2",px="$space.1",on_click=function()switch(nil)end,
                            ds.Icon {name="remote-server",size=15,color="$text.secondary"},
                            ui.text {machine.name,literal=true,min_w=0,truncate=true,grow=1,text_size="$font.size.sm"}},
                        preference(get),
                        ui.show(function()return get().saved and not get().default and not get().in_use end,function()
                            return ds.IconButton {label="Forget profile",tooltip="Forget profile",icon="trash-bin-minimalistic",tone="quiet",size="sm",
                                on_click=function()c.fire("forget_host",{key=get().key})end}
                        end)},
                    ui.show(function()
                        local s=c.state:get()
                        return s.new_draft and s.draft.text~="" and not s.draft.uncertain
                    end,function()
                        return row(c.button("Copy draft here",function()switch(true)end,"ghost","copy-draft-"..machine.index))
                    end)}
            end,function(machine)return machine.key end))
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
    local feedback=require("@app/screens/chat/feedback_voice")
    local slot="queue-"..item.id
    local owner=c.state:peek().token
    local function pending()
        return owner~=c.state:get().token or feedback.pending(slot)
    end
    local body=ui.use_state(item.text)
    local function blocked()
        return pending() or item.editing or body:get()~=item.text or c.j().rollout~=nil
    end
    local function action(kind,args)
        if pending() then return end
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
    local label=if item.editing then "On hold" elseif item.mode=="steer" then "Steering…" elseif item.mode=="after_yield" then "After turn" else "Queued"
    return card(title(label..(if item.attachments>0 then " · "..item.attachments.." attached" else "")),
        if item.skill then line(item.skill) else nil,
        if item.media then line(table.concat(item.media," · ")) else nil,
        feedback.field({value=body,reply={scope="queue",key=item.id,button="queue-attach-"..item.id},rows=2,max_rows=6,w_full=true},slot,true,nil,{queue=item.id}),
        Pastes.previews(c,body,function()return item.pastes end),
        ui.show(function()return body:get()~=item.text end,function()return line("Save changes before sending.")end),
        row(ds.Button {"Steer",size="sm",tone="ghost",tooltip="Guide this turn after work already in progress",
                disabled=function()return blocked() or not c.j().running or item.mode=="steer" end,
                on_click=function()action("mode",{mode="steer"})end},
            ds.Button {"Send now",size="sm",tone="secondary",tooltip="Stop this turn and start the selected message",
                disabled=blocked,on_click=function()action("interrupt")end},
            c.button("Delay",function()action("mode",{mode="after_yield"})end,nil,nil,
                function()return blocked() or item.mode=="after_yield" end)),
        row(c.button("Save",function()action("edit",{text=body:peek()})end,"secondary","queue-save-"..item.id,pending),
            c.button(if item.editing then "Resume" else "Hold",function()action("hold",{editing=not item.editing})end,nil,nil,
                function()return pending() or body:get()~=item.text end),
            c.button("↑",function()move(true)end),c.button("↓",function()move(false)end),
            c.button("Remove",function()action("remove")end,"danger",nil,pending)))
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

local ContextBuckets=require("@app/screens/chat/context_buckets")

local function context(c)
    local threshold=ui.state("threshold","")
    return column(title(function()return tostring(c.j().prompt_tokens or "—").." / "..tostring(c.j().budget or "—").." tokens"end),
        ui.show(function()local d=c.j().details return type(d)=="table" and d.categories~=nil end,function()
            return card(line(function()
                local d=c.j().details or {}
                local m=d.meter or {}
                return (if d.estimated then "Estimated" else "Reported").." · "..(m.route or d.model or "Current session")
            end),ContextBuckets(function()return c.j().details or {} end,function()return c.j().budget end),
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

local function scrolling(c)
    return ui.column {grow=1,basis=0,gap="$space.2",min_h=0,w_full=true,
        ui.scroll {grow=1,basis=0,w_full=true,
            ui.switch(c.panel,{
                Hosts=function()return hosts(c)end, Models=function()return models(c)end,
                Routing=function()return routes.routing(c)end, Cache=function()return routes.cache(c,formatted)end,
                Topics=function()return topics(c)end, Usage=function()return routes.usage(c)end,
                Context=function()return context(c)end,Results=function()return results(c)end,
                Swarm=function()return swarm(c)end,Todos=function()return swarm(c)end,Tools=function()return skills.tools(c)end,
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
                            ui.show(function()return c.j().retry_ready and not c.j().rollout end,function()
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
                    ui.presence(function()return c.state:get().token end,function()
                        return each(function()return c.j().queue end,function(item)return QueueItem {c=c,item=item}end,
                            function(r)return r.id..r.mode..tostring(r.editing)..r.text..table.concat(r.media or {},",") end)
                    end))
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
function M.view(c)
    -- The skill list owns its viewport so the search field stays in place.
    local function catalog() return skills.panel(c) end
    return ui.switch(c.panel, { Skills=catalog, Mode=catalog }, function() return scrolling(c) end)
end
return M
